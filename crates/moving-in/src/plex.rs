//! Plex's API, as the move reads it (moving-in.md): plex.tv for signing in
//! (Plex's PIN flow, as Plex's own clients use it), the account's servers,
//! its Home users, switching to one, and their shares; a Plex Media Server
//! for its libraries and what's in them. Nothing here writes to Plex:
//! switching to a Home user is a read of Plex's.
//!
//! Every answer is untrusted: bounded by [`OutsideClient`], pages of at most
//! [`PAGE`] items, text trimmed. Tokens go only in the `X-Plex-Token`
//! header, never in an address, so nothing logged carries one; each client
//! is made with them in its redactor too.

use std::collections::BTreeMap;
use std::time::Duration;

use context::Context;
use integrations::{Budget, Call, Limits, Method, OutsideClient, OutsideError, Reach, Redactor, Secret, StatusCode};
use quick_xml::events::Event;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use url::Url;

/// Items asked for in one page of a library (moving-in.md#limits).
pub const PAGE: u32 = 1000;
/// The most items read of one library, whatever it says it holds.
pub const ITEMS_AT_MOST: u32 = 2_000_000;
/// Items asked for whole in one call (`library/metadata/1,2,3`): Plex
/// answered 50 in half a second, and the address stays short.
pub const WHOLE_AT_ONCE: usize = 50;
/// Text fields are cut to this many characters.
pub const TEXT_AT_MOST: usize = 500;
/// The largest answer read from Plex: a page of 1,000 items with their
/// media is a few megabytes.
const ANSWER_AT_MOST: usize = 32 * 1024 * 1024;
/// How long a call to Plex may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a server is given to answer when its addresses are tried.
pub const TRY_TIMEOUT: Duration = Duration::from_secs(4);
/// How long a profile picture may take, its redirects to another host
/// (a Gravatar) included.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(20);
/// What the server says it is to Plex.
const PRODUCT: &str = "Bosh";
/// The largest picture read from Plex (moving-in.md#limits).
pub const PICTURE_AT_MOST: usize = 20 * 1024 * 1024;

/// Where Plex is: plex.tv, its sign-in page, and what plex.tv may reach.
/// Tests stand a fake in for them ([`crate::fake`]).
#[derive(Debug, Clone)]
pub struct PlexUrls {
    pub tv: Url,
    /// The page the administrator allows the server on.
    pub app: Url,
    /// What plex.tv's client may reach: the internet only, but for tests.
    pub tv_reach: Reach,
}

impl Default for PlexUrls {
    fn default() -> Self {
        Self {
            #[expect(clippy::unwrap_used, reason = "a constant address")]
            tv: Url::parse("https://plex.tv/").unwrap(),
            #[expect(clippy::unwrap_used, reason = "a constant address")]
            app: Url::parse("https://app.plex.tv/auth").unwrap(),
            tv_reach: Reach::Public,
        }
    }
}

/// Requests to Plex at most 20 a second, two at once (moving-in.md#limits).
pub fn limits() -> Limits {
    Limits { per_window: 20, window: Duration::from_secs(1), at_once: 2 }
}

/// Plex didn't answer as hoped. Never carries a token: addresses are
/// said by their host only.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlexError {
    /// Plex refused the token (a 401): the sign-in is needed again.
    #[error("Plex refused the sign-in")]
    Refused,
    /// Plex can't be reached, or it's having trouble (a 5xx).
    #[error("Plex can't be reached: {0}")]
    Unreachable(String),
    /// There's no such thing on Plex.
    #[error("Plex has no such thing")]
    NotFound,
    /// Plex's answer can't be read.
    #[error("Plex's answer can't be read: {0}")]
    Unreadable(String),
    /// Plex won't give this (a 403) to a token it may take for the rest: a
    /// DVR that needs a Plex Pass the account hasn't, a library not shared,
    /// a wrong PIN switching to a Home user. Each caller says whether that
    /// stops the step (as a refused sign-in) or leaves the one thing
    /// behind.
    #[error("Plex won't give this")]
    Forbidden,
}

impl From<OutsideError> for PlexError {
    fn from(err: OutsideError) -> Self {
        Self::Unreachable(err.to_string())
    }
}

/// An answer too large or a redirect the server can't follow belongs
/// to the picture. Waiting for plex.tv won't make that answer usable.
fn item_error(err: OutsideError) -> PlexError {
    match err {
        OutsideError::TooLarge { .. }
        | OutsideError::Forbidden { .. }
        | OutsideError::BadAddress
        | OutsideError::InsecureRedirect { .. }
        | OutsideError::TooManyRedirects { .. } => PlexError::Unreadable(err.to_string()),
        _ => err.into(),
    }
}

/// A PIN Plex gave for signing in.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pin {
    pub id: i64,
    pub code: String,
    #[serde(default)]
    pub auth_token: Option<String>,
}

/// The signed-in Plex account.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: i64,
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub thumb: Option<String>,
}

/// A device of the account's: a server, when it provides one.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub product_version: Option<String>,
    pub client_identifier: String,
    #[serde(default)]
    pub provides: String,
    #[serde(default)]
    pub owned: bool,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub connections: Vec<Connection>,
}

impl Resource {
    pub fn is_server(&self) -> bool {
        self.provides.split(',').any(|p| p.trim() == "server")
    }
}

/// One of a server's addresses, as plex.tv gives it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub uri: String,
    #[serde(default)]
    pub local: bool,
    #[serde(default)]
    pub relay: bool,
}

/// A Plex Home user: the administrator, managed users (kids' among them),
/// and members with Plex accounts of their own.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeUser {
    pub id: i64,
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub thumb: Option<String>,
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub guest: bool,
    /// A managed user's: restricted by a profile or filters.
    #[serde(default)]
    pub restricted: bool,
    /// `little_kid`, `older_kid` or `teen`, for managed users with a preset.
    #[serde(default)]
    pub restriction_profile: Option<String>,
    /// Switching to them asks for their PIN.
    #[serde(default)]
    pub protected: bool,
}

#[derive(Deserialize)]
struct HomeUsers {
    #[serde(default)]
    users: Vec<HomeUser>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Switched {
    auth_token: String,
}

/// What `/api/users` says of a user beyond the Home's list: their filters
/// for movies, TV and music, as Plex writes them (`label=Kids&contentRating=G%2CPG`),
/// and whether they see every library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserFilters {
    pub id: i64,
    pub home: bool,
    pub movies: String,
    pub television: String,
    pub music: String,
    pub all_libraries: bool,
}

impl UserFilters {
    /// Whether movies' and TV's filters aren't the same, read: parts in
    /// another order, or written another way, are the same.
    pub fn by_type_differ(&self) -> bool {
        fn parts(filter: &str) -> Vec<Vec<String>> {
            let decoded = |t: &str| -> String {
                url::form_urlencoded::parse(t.as_bytes())
                    .map(|(k, v)| {
                        let mut values: Vec<String> = v.split(',').map(|v| v.trim().to_ascii_lowercase()).collect();
                        values.sort_unstable();
                        values.dedup();
                        format!("{k}={}", values.join(","))
                    })
                    .collect()
            };
            let mut parts: Vec<Vec<String>> = filter
                .split('&')
                .filter(|p| !p.trim().is_empty())
                .map(|p| {
                    let mut terms: Vec<String> = p.split('|').map(decoded).collect();
                    terms.sort();
                    terms
                })
                .collect();
            parts.sort();
            parts.dedup();
            parts
        }
        parts(&self.movies) != parts(&self.television)
    }
}

/// A Plex server's answers are in a `MediaContainer`.
#[derive(Deserialize)]
struct Container<T> {
    #[serde(rename = "MediaContainer")]
    media_container: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    machine_identifier: String,
}

#[derive(Deserialize)]
struct Sections {
    #[serde(rename = "Directory", default)]
    directory: Vec<Section>,
}

/// A Plex library.
#[derive(Debug, Clone, Deserialize)]
pub struct Section {
    pub key: String,
    /// movie, show, artist, photo
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub uuid: String,
    #[serde(rename = "Location", default)]
    pub locations: Vec<SectionLocation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SectionLocation {
    pub path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    size: Option<u32>,
    #[serde(default)]
    total_size: Option<u32>,
    #[serde(rename = "Metadata", default)]
    metadata: Vec<Item>,
}

/// An item of a Plex library, as a listing gives it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    #[serde(deserialize_with = "text_or_number")]
    pub rating_key: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub year: Option<i64>,
    /// The agent's own id: `plex://movie/…`, or an older agent's
    /// (`com.plexapp.agents.imdb://tt0111161?lang=en`).
    #[serde(default)]
    pub guid: Option<String>,
    #[serde(rename = "Guid", default)]
    pub guids: Vec<GuidTag>,
    #[serde(default)]
    pub view_count: Option<i64>,
    #[serde(default)]
    pub view_offset: Option<i64>,
    /// Seconds since 1970.
    #[serde(default)]
    pub last_viewed_at: Option<i64>,
    /// When Plex added it: seconds since 1970.
    #[serde(default)]
    pub added_at: Option<i64>,
    /// 0 to 10.
    #[serde(default)]
    pub user_rating: Option<f64>,
    #[serde(default, deserialize_with = "maybe_text_or_number")]
    pub grandparent_rating_key: Option<String>,
    #[serde(default)]
    pub grandparent_title: Option<String>,
    #[serde(default)]
    pub grandparent_guid: Option<String>,
    #[serde(default)]
    pub parent_index: Option<i64>,
    #[serde(default)]
    pub index: Option<i64>,
    #[serde(rename = "Media", default)]
    pub media: Vec<Media>,
    /// A season's or an episode's parent (its season, for an episode).
    #[serde(default, deserialize_with = "maybe_text_or_number")]
    pub parent_rating_key: Option<String>,
    #[serde(default)]
    pub title_sort: Option<String>,
    #[serde(default)]
    pub original_title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub tagline: Option<String>,
    /// `YYYY-MM-DD`.
    #[serde(default)]
    pub originally_available_at: Option<String>,
    #[serde(default)]
    pub content_rating: Option<String>,
    /// Its poster and background: paths on the server.
    #[serde(default)]
    pub thumb: Option<String>,
    #[serde(default)]
    pub art: Option<String>,
    /// The fields someone edited, which Plex locks. Only an item read
    /// whole ([`PlexServer::metadata_of`]) has them: Plex's listings leave them out, whatever they're asked.
    #[serde(rename = "Field", default)]
    pub fields: Vec<FieldTag>,
    #[serde(rename = "Label", default)]
    pub labels: Vec<Tag>,
    #[serde(rename = "Genre", default)]
    pub genres: Vec<Tag>,
    /// Intro and credits markers, where asked for.
    #[serde(rename = "Marker", default)]
    pub markers: Vec<MarkerTag>,
    /// Its pictures by kind (a logo among them), on newer servers.
    #[serde(rename = "Image", default)]
    pub images: Vec<ImageTag>,
    /// A collection or playlist made by a filter.
    #[serde(default, deserialize_with = "flag")]
    pub smart: bool,
    /// A smart collection's or playlist's filter: a listing's address.
    #[serde(default)]
    pub content: Option<String>,
    /// A collection's order: 0 by release, 1 by title, 2 its own.
    #[serde(default, deserialize_with = "maybe_text_or_number")]
    pub collection_sort: Option<String>,
    /// `video`, `audio` or `photo`, for a playlist.
    #[serde(default)]
    pub playlist_type: Option<String>,
    /// A DVR program's channel, as Plex's guide has it.
    #[serde(default, deserialize_with = "maybe_text_or_number")]
    pub channel_identifier: Option<String>,
    #[serde(default)]
    pub channel_call_sign: Option<String>,
    #[serde(default, deserialize_with = "maybe_text_or_number")]
    pub channel_vcn: Option<String>,
}

/// A play in the server's history (`/status/sessions/history/all`), as
/// python-plexapi reads Plex's: whose (the server's own account id: 1 for
/// its owner, a Home member's or a friend's plex.tv id otherwise), what,
/// when and on which of the server's devices.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Play {
    /// `/status/sessions/history/<id>`.
    #[serde(default)]
    pub history_key: Option<String>,
    #[serde(default, deserialize_with = "maybe_text_or_number")]
    pub rating_key: Option<String>,
    /// Seconds since 1970.
    #[serde(default, deserialize_with = "maybe_number")]
    pub viewed_at: Option<i64>,
    #[serde(rename = "accountID", default, deserialize_with = "maybe_number")]
    pub account_id: Option<i64>,
    #[serde(rename = "deviceID", default, deserialize_with = "maybe_number")]
    pub device_id: Option<i64>,
    #[serde(rename = "librarySectionID", default, deserialize_with = "maybe_text_or_number")]
    pub section: Option<String>,
}

impl Play {
    /// Plex's id for it: the end of its history key.
    pub fn id(&self) -> Option<&str> {
        let id = self.history_key.as_deref()?.trim().strip_prefix("/status/sessions/history/")?;
        (!id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric())).then_some(id)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Plays {
    #[serde(default)]
    total_size: Option<u32>,
    #[serde(rename = "Metadata", default)]
    metadata: Vec<Play>,
}

/// One of the server's devices (`/devices`): what plays name by id.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Device {
    #[serde(default, deserialize_with = "maybe_number")]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub platform: Option<String>,
}

#[derive(Deserialize)]
struct Devices {
    #[serde(rename = "Device", default)]
    device: Vec<Device>,
}

/// A field Plex keeps locked, because someone edited it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FieldTag {
    #[serde(default)]
    pub name: String,
    #[serde(default, deserialize_with = "flag")]
    pub locked: bool,
}

/// A tag on an item: a genre, a label.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Tag {
    #[serde(default)]
    pub tag: String,
}

/// A marker: `intro`, `credits` or `commercial`, in milliseconds.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkerTag {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub start_time_offset: i64,
    #[serde(default)]
    pub end_time_offset: i64,
}

/// One of an item's pictures: `coverPoster`, `background`, `clearLogo`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ImageTag {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub url: String,
}

/// One of a library's tags (a genre, a person, a collection), by its id
/// in filters.
#[derive(Debug, Clone, Deserialize)]
pub struct TagEntry {
    #[serde(deserialize_with = "text_or_number")]
    pub key: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Deserialize)]
struct Tags {
    #[serde(rename = "Directory", default)]
    directory: Vec<TagEntry>,
}

/// A library's row on Plex's home screens, as its managed hubs say: a
/// collection's identifier ends with its rating key.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hub {
    #[serde(default)]
    pub identifier: String,
    #[serde(default, deserialize_with = "flag")]
    pub promoted_to_recommended: bool,
    #[serde(default, deserialize_with = "flag")]
    pub promoted_to_own_home: bool,
    #[serde(default, deserialize_with = "flag")]
    pub promoted_to_shared_home: bool,
}

impl Hub {
    /// The collection it is, by its rating key: `custom.collection.1.123`.
    pub fn collection(&self) -> Option<&str> {
        let rest = self.identifier.strip_prefix("custom.collection.")?;
        rest.rsplit('.').next().filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))
    }
}

#[derive(Deserialize)]
struct Hubs {
    #[serde(rename = "Hub", default)]
    hub: Vec<Hub>,
}

/// A DVR recording rule (Plex's recording schedule).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    #[serde(deserialize_with = "text_or_number")]
    pub key: String,
    /// 1 a movie, 2 a show, 4 one airing.
    #[serde(rename = "type", default)]
    pub kind: Option<i64>,
    #[serde(rename = "targetLibrarySectionID", default, deserialize_with = "maybe_text_or_number")]
    pub target_section: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(rename = "Setting", default)]
    pub settings: Vec<Setting>,
    /// What it records: a show, or a movie or airing.
    #[serde(rename = "Directory", default)]
    pub directory: Option<Item>,
    #[serde(rename = "Video", default)]
    pub video: Option<Item>,
}

impl Subscription {
    /// A setting's value, as text.
    pub fn setting(&self, id: &str) -> Option<String> {
        let setting = self.settings.iter().find(|s| s.id == id)?;
        match &setting.value {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            serde_json::Value::Bool(b) => Some(if *b { "1" } else { "0" }.to_owned()),
            _ => None,
        }
    }

    /// The program it records.
    pub fn program(&self) -> Option<&Item> {
        self.directory.as_ref().or(self.video.as_ref())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Setting {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub value: serde_json::Value,
}

#[derive(Deserialize)]
struct Subscriptions {
    #[serde(rename = "MediaSubscription", default)]
    media_subscription: Vec<Subscription>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct GuidTag {
    pub id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Media {
    #[serde(rename = "Part", default)]
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Part {
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub size: Option<i64>,
}

impl Item {
    /// Its files, with their sizes.
    pub fn files(&self) -> Vec<(String, i64)> {
        self.media.iter().flat_map(|m| &m.parts).filter_map(|p| Some((p.file.clone()?, p.size.unwrap_or(-1)))).collect()
    }

    /// Its provider ids, as `provider:value`: tmdb, tvdb, imdb, the first
    /// of each.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        let tags = self.guids.iter().filter_map(|g| provider_id(&g.id));
        for id in tags.chain(self.guid.as_deref().and_then(legacy_id)) {
            let provider = |id: &str| id.split(':').next().map(str::to_owned);
            if !ids.iter().any(|known| provider(known) == provider(&id)) {
                ids.push(id);
            }
        }
        ids
    }
}

/// `imdb://tt0111161`, `tmdb://278`, `tvdb://81189` as `provider:value`.
pub fn provider_id(guid: &str) -> Option<String> {
    let (scheme, value) = guid.split_once("://")?;
    let provider = match scheme {
        "imdb" => "imdb",
        "tmdb" => "tmdb",
        "tvdb" => "tvdb",
        _ => return None,
    };
    let value = value.trim();
    clean_id(provider, value).map(|v| format!("{provider}:{v}"))
}

/// An older agent's guid (`com.plexapp.agents.themoviedb://278?lang=en`)
/// as `provider:value`. An episode's (`…thetvdb://81189/1/1`) isn't one:
/// its show's id with its numbers, which [`legacy_episode`] reads.
pub fn legacy_id(guid: &str) -> Option<String> {
    let (scheme, rest) = guid.split_once("://")?;
    let provider = match scheme.strip_prefix("com.plexapp.agents.")? {
        "imdb" => "imdb",
        "themoviedb" => "tmdb",
        "thetvdb" => "tvdb",
        _ => return None,
    };
    let value = rest.split(['?', '#']).next()?;
    if value.contains('/') {
        return None;
    }
    clean_id(provider, value).map(|v| format!("{provider}:{v}"))
}

/// An older agent's episode guid: its show's id, season and number.
pub fn legacy_episode(guid: &str) -> Option<(String, i64, i64)> {
    let (scheme, rest) = guid.split_once("://")?;
    let provider = match scheme.strip_prefix("com.plexapp.agents.")? {
        "thetvdb" => "tvdb",
        "themoviedb" => "tmdb",
        _ => return None,
    };
    let value = rest.split(['?', '#']).next()?;
    let mut parts = value.split('/');
    let (show, season, episode) = (parts.next()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    Some((clean_id(provider, show).map(|v| format!("{provider}:{v}"))?, season, episode))
}

/// An id as the catalog keeps it: digits for TMDB and TheTVDB, `tt` and
/// digits for IMDb.
fn clean_id(provider: &str, value: &str) -> Option<String> {
    let ok = match provider {
        "imdb" => value.strip_prefix("tt").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())),
        _ => !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()),
    } && value.len() <= 20;
    ok.then(|| value.to_owned())
}

fn text_or_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => Ok(s),
        serde_json::Value::Number(n) => Ok(n.to_string()),
        _ => Err(serde::de::Error::custom("not text or a number")),
    }
}

/// Plex's flags: `true`, `1` or `"1"`.
fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Bool(b) => b,
        serde_json::Value::Number(n) => n.as_i64().is_some_and(|n| n != 0),
        serde_json::Value::String(s) => s == "1" || s.eq_ignore_ascii_case("true"),
        _ => false,
    })
}

/// A number Plex gives as a number or as text.
fn maybe_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(match Option::<serde_json::Value>::deserialize(d)? {
        Some(serde_json::Value::Number(n)) => n.as_i64(),
        Some(serde_json::Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    })
}

fn maybe_text_or_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

/// `text` cut to [`TEXT_AT_MOST`] characters, without control characters.
pub fn trimmed(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(TEXT_AT_MOST).collect::<String>().trim().to_owned()
}

/// `text` cut to `at_most` characters, without control characters but
/// line breaks.
pub fn trimmed_to(text: &str, at_most: usize) -> String {
    text.chars().filter(|c| !c.is_control() || *c == '\n').take(at_most).collect::<String>().trim().to_owned()
}

/// Asks plex.tv as the server's own client: its id stays the same for
/// as long as the server runs, as Plex's PIN flow wants.
#[derive(Clone)]
pub struct PlexTv {
    urls: PlexUrls,
    client_id: String,
    http: OutsideClient,
}

impl PlexTv {
    pub fn new(context: Context, urls: PlexUrls, client_id: String, tokens: &[&Secret]) -> Result<Self, PlexError> {
        let budget = Budget::new(context.clone(), limits());
        let http = OutsideClient::new(context, urls.tv_reach, budget, Redactor::new(tokens.iter().copied()))?;
        Ok(Self { urls, client_id, http })
    }

    /// The same, with `tokens` in its redactor too.
    pub fn with_tokens(&self, context: Context, tokens: &[&Secret]) -> Result<Self, PlexError> {
        Self::new(context, self.urls.clone(), self.client_id.clone(), tokens)
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    fn url(&self, path: &str) -> Result<Url, PlexError> {
        self.urls.tv.join(path).map_err(|_| PlexError::Unreadable("an address".to_owned()))
    }

    fn call(&self, method: Method, url: Url, token: Option<&Secret>) -> Call {
        let mut call = Call::new(method, url).timeout(CALL_TIMEOUT).at_most(ANSWER_AT_MOST).interactive();
        headers(&mut call, &self.client_id, token, "application/json");
        call
    }

    /// Starts Plex's PIN flow: the PIN, and the page the administrator
    /// allows the server on.
    pub async fn start_pin(&self) -> Result<(Pin, Url), PlexError> {
        let mut url = self.url("api/v2/pins")?;
        url.query_pairs_mut().append_pair("strong", "true");
        let pin: Pin = read_json(self.http.send(self.call(Method::POST, url, None)).await?)?;
        let mut page = self.urls.app.clone();
        let fragment = format!(
            "?clientID={}&code={}&context%5Bdevice%5D%5Bproduct%5D={PRODUCT}",
            encode(&self.client_id),
            encode(&pin.code)
        );
        page.set_fragment(Some(&fragment));
        Ok((pin, page))
    }

    /// The PIN's token, once the administrator allowed it.
    pub async fn check_pin(&self, id: i64) -> Result<Option<Secret>, PlexError> {
        let url = self.url(&format!("api/v2/pins/{id}"))?;
        let pin: Pin = read_json(self.http.send(self.call(Method::GET, url, None)).await?)?;
        Ok(pin.auth_token.filter(|t| !t.is_empty()).map(Secret::new))
    }

    /// The account `token` signs in as.
    pub async fn account(&self, token: &Secret) -> Result<Account, PlexError> {
        let url = self.url("api/v2/user")?;
        read_json(self.http.send(self.call(Method::GET, url, Some(token))).await?)
    }

    /// The account's servers, with their addresses.
    pub async fn servers(&self, token: &Secret) -> Result<Vec<Resource>, PlexError> {
        let mut url = self.url("api/v2/resources")?;
        url.query_pairs_mut().append_pair("includeHttps", "1").append_pair("includeRelay", "1");
        let resources: Vec<Resource> = read_json(self.http.send(self.call(Method::GET, url, Some(token))).await?)?;
        Ok(resources.into_iter().filter(Resource::is_server).collect())
    }

    /// The account's Home users, the administrator among them.
    pub async fn home_users(&self, token: &Secret) -> Result<Vec<HomeUser>, PlexError> {
        let url = self.url("api/v2/home/users")?;
        match self.http.send(self.call(Method::GET, url, Some(token))).await {
            // An account without a Home has no users but itself.
            Ok(answer) if answer.status == StatusCode::NOT_FOUND => Ok(Vec::new()),
            Ok(answer) => Ok(read_json::<HomeUsers>(answer)?.users),
            Err(err) => Err(err.into()),
        }
    }

    /// Reads the avatar URL Plex gave for a Home user: none for the
    /// initial-only picture Plex makes for one who never chose one. Only
    /// plex.tv gets its token, and cross-origin redirects strip the
    /// request headers.
    pub async fn profile_picture(&self, token: &Secret, thumb: &str) -> Result<Option<Vec<u8>>, PlexError> {
        let url = self.url(thumb)?;
        let own = url.origin() == self.urls.tv.origin();
        if !own && url.scheme() != "https" {
            return Err(PlexError::Unreadable("a profile picture's address".to_owned()));
        }
        if self.initial_only(&url) {
            return Ok(None);
        }
        let mut call = Call::get(url).timeout(PICTURE_TIMEOUT).at_most(accounts::household::PICTURE_AT_MOST);
        if own {
            headers(&mut call, &self.client_id, Some(token), "image/*");
        } else {
            accept(&mut call, "image/*");
        }
        match self.http.send(call).await {
            // Sent on to the initial-only picture: nothing to bring, however
            // it answers.
            Ok(answer) if self.initial_only(&answer.url) => Ok(None),
            Ok(answer) => Ok(Some(checked(answer)?.body)),
            Err(err) => Err(item_error(err)),
        }
    }

    /// Whether `url` is Plex's own initial-only picture (plex.tv's
    /// `/avatars/<color>/<initial>/…`), what a Gravatar with none falls
    /// back to.
    fn initial_only(&self, url: &Url) -> bool {
        url.origin() == self.urls.tv.origin() && url.path().starts_with("/avatars/")
    }

    /// Switches to a Home user, as the Home's administrator, with their PIN
    /// where Plex asks for one: their own plex.tv token.
    pub async fn switch(&self, token: &Secret, user: &str, pin: Option<&str>) -> Result<Secret, PlexError> {
        let url = self.url(&format!("api/v2/home/users/{}/switch", encode(user)))?;
        let mut call = self.call(Method::POST, url, Some(token));
        // The PIN goes in the body, never in an address.
        let body = {
            let mut body = url::form_urlencoded::Serializer::new(String::new());
            if let Some(pin) = pin {
                body.append_pair("pin", pin);
            }
            body.finish()
        };
        call.body = Some(body.into_bytes());
        call.headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/x-www-form-urlencoded"),
        );
        let switched: Switched = read_json(self.http.send(call).await?)?;
        Ok(Secret::new(switched.auth_token))
    }

    /// Who the server's users are beyond the Home's list: their filters,
    /// and who's in the Home and who's a friend.
    pub async fn users(&self, token: &Secret, server: &str) -> Result<Vec<UserFilters>, PlexError> {
        let url = self.url("api/users")?;
        let mut call = self.call(Method::GET, url, Some(token));
        accept(&mut call, "application/xml");
        let answer = checked(self.http.send(call).await?)?;
        Ok(read_users(&answer.body, server))
    }

    /// The libraries the server shares with each of its users, by their
    /// ids: Plex's library keys.
    pub async fn shares(&self, token: &Secret, server: &str) -> Result<BTreeMap<i64, Vec<String>>, PlexError> {
        let url = self.url(&format!("api/servers/{}/shared_servers", encode(server)))?;
        let mut call = self.call(Method::GET, url, Some(token));
        accept(&mut call, "application/xml");
        let answer = checked(self.http.send(call).await?)?;
        Ok(read_shares(&answer.body))
    }
}

/// A Plex Media Server, at one address, read with one token.
#[derive(Clone)]
pub struct PlexServer {
    base: Url,
    client_id: String,
    http: OutsideClient,
}

impl PlexServer {
    /// The server at `base`; its reach follows its address, so a server
    /// on the local network is reached there.
    pub async fn new(
        context: Context,
        base: Url,
        client_id: String,
        budget: Budget,
        tokens: &[&Secret],
    ) -> Result<Self, PlexError> {
        let reach = Reach::of(&base).await?;
        let http = OutsideClient::new(context, reach, budget, Redactor::new(tokens.iter().copied()))?;
        Ok(Self { base, client_id, http })
    }

    pub fn base(&self) -> &Url {
        &self.base
    }

    fn call(&self, path: &str, token: &Secret) -> Result<Call, PlexError> {
        self.call_as(path, Some(token))
    }

    fn call_as(&self, path: &str, token: Option<&Secret>) -> Result<Call, PlexError> {
        let url = self.base.join(path).map_err(|_| PlexError::Unreadable("an address".to_owned()))?;
        let mut call = Call::get(url).timeout(CALL_TIMEOUT).at_most(ANSWER_AT_MOST);
        headers(&mut call, &self.client_id, token, "application/json");
        Ok(call)
    }

    /// The server's machine identifier, quickly: whether it answers at this
    /// address, and which server it is. Asked without a token, which goes
    /// only to the server once it's known to be the one chosen.
    pub async fn identity(&self) -> Result<String, PlexError> {
        let call = self.call_as("identity", None)?.timeout(TRY_TIMEOUT).interactive();
        let identity: Container<Identity> = read_json(self.http.send(call).await?)?;
        Ok(identity.media_container.machine_identifier)
    }

    pub async fn sections(&self, token: &Secret) -> Result<Vec<Section>, PlexError> {
        let sections: Container<Sections> = read_json(self.http.send(self.call("library/sections", token)?).await?)?;
        Ok(sections.media_container.directory)
    }

    /// How many items of `kind` (Plex's type number) a library holds, by
    /// `filter` (`unwatched=0`, `inProgress=1`, `userRating>>=0`), as
    /// `token` sees them.
    pub async fn count(&self, token: &Secret, section: &str, kind: u8, filter: Option<&str>) -> Result<u32, PlexError> {
        let page = self.page(token, section, kind, filter, 0, 0).await?;
        Ok(page.total_size.or(page.size).unwrap_or(0))
    }

    /// Up to `size` items of `kind`, from `start`.
    pub async fn items(
        &self,
        token: &Secret,
        section: &str,
        kind: u8,
        filter: Option<&str>,
        start: u32,
        size: u32,
    ) -> Result<(Vec<Item>, u32), PlexError> {
        let size = size.min(PAGE);
        let page = self.page(token, section, kind, filter, start, size).await?;
        let got = page.metadata.len() as u32;
        // Without a total, a full page means there may be more.
        let total = page.total_size.unwrap_or(if got >= size { u32::MAX } else { start + got });
        Ok((page.metadata, total))
    }

    async fn page(
        &self,
        token: &Secret,
        section: &str,
        kind: u8,
        filter: Option<&str>,
        start: u32,
        size: u32,
    ) -> Result<Page, PlexError> {
        let mut path = format!("library/sections/{}/all?type={kind}&includeGuids=1", encode(section));
        if let Some(filter) = filter {
            path.push('&');
            path.push_str(filter);
        }
        self.page_of(token, &path, start, size).await
    }

    async fn page_of(&self, token: &Secret, path: &str, start: u32, size: u32) -> Result<Page, PlexError> {
        let mut call = self.call(path, token)?;
        call.headers.insert("X-Plex-Container-Start", start.into());
        call.headers.insert("X-Plex-Container-Size", size.into());
        let page: Container<Page> = read_json(self.http.send(call).await?)?;
        let mut page = page.media_container;
        page.metadata.truncate(PAGE as usize);
        Ok(page)
    }

    /// Every item a listing at `path` holds, a page at a time, up to
    /// [`ITEMS_AT_MOST`].
    async fn all_of(&self, token: &Secret, path: &str) -> Result<Vec<Item>, PlexError> {
        let mut items = Vec::new();
        let mut start = 0u32;
        loop {
            let page = self.page_of(token, path, start, PAGE).await?;
            let got = page.metadata.len() as u32;
            let total = page.total_size.unwrap_or(if got >= PAGE { u32::MAX } else { start + got });
            items.extend(page.metadata);
            start += got;
            if got == 0 || start >= total || start >= ITEMS_AT_MOST {
                return Ok(items);
            }
        }
    }

    /// A library's tags of `field` (`genre`, `label`, `actor`,
    /// `collection`…) for items of `kind`: their ids in filters, and their
    /// names.
    pub async fn tags(&self, token: &Secret, section: &str, field: &str, kind: u8) -> Result<Vec<TagEntry>, PlexError> {
        let path = format!("library/sections/{}/{}?type={kind}", encode(section), encode(field));
        let tags: Container<Tags> = read_json(self.http.send(self.call(&path, token)?).await?)?;
        let mut tags = tags.media_container.directory;
        tags.truncate(ITEMS_AT_MOST as usize);
        Ok(tags)
    }

    /// A library's collections.
    pub async fn collections(&self, token: &Secret, section: &str) -> Result<Vec<Item>, PlexError> {
        self.all_of(token, &format!("library/sections/{}/collections?includeGuids=1", encode(section))).await
    }

    /// What a collection holds now, in its order (a smart one's, as its
    /// filter finds it).
    pub async fn collection_items(&self, token: &Secret, key: &str) -> Result<Vec<Item>, PlexError> {
        self.all_of(token, &format!("library/collections/{}/children", encode(key))).await
    }

    /// A library's rows on Plex's home screens.
    pub async fn hubs(&self, token: &Secret, section: &str) -> Result<Vec<Hub>, PlexError> {
        let path = format!("hubs/sections/{}/manage", encode(section));
        let hubs: Container<Hubs> = read_json(self.http.send(self.call(&path, token)?).await?)?;
        Ok(hubs.media_container.hub)
    }

    /// Up to [`WHOLE_AT_ONCE`] items, whole, in one call
    /// (`library/metadata/1,2,3`): what listings leave out, their locked
    /// fields and every genre and label among it. Plex gives those it
    /// has, in no promised order; one gone since is left out. Callers ask
    /// in batches: more keys than [`WHOLE_AT_ONCE`] are refused.
    pub async fn metadata_of(&self, token: &Secret, keys: &[&str]) -> Result<Vec<Item>, PlexError> {
        if keys.len() > WHOLE_AT_ONCE {
            return Err(PlexError::Unreadable(format!("more than {WHOLE_AT_ONCE} items asked for at once")));
        }
        let keys: Vec<String> = keys.iter().map(|k| encode(k)).collect();
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let path = format!("library/metadata/{}", keys.join(","));
        let answer = self.item_answer(self.call(&path, token)?, keys.len() > 1).await?;
        let page: Container<Page> = read_json(answer)?;
        let mut items = page.media_container.metadata;
        items.truncate(WHOLE_AT_ONCE);
        Ok(items)
    }

    /// What Plex answers about an item, or `several` at once. A failure is
    /// theirs, not Plex being away, only while Plex still answers its
    /// identity: a 500, as it gives for a damaged title, and an answer that
    /// is too large or redirected where the server may not go. So is a
    /// timeout, a lost connection or a proxy's error for several, which a
    /// slow server or one bad title can cause every time: they are then
    /// read one at a time. Other errors and rate limits wait for Plex.
    async fn item_answer(&self, call: Call, several: bool) -> Result<integrations::Answer, PlexError> {
        let (why, theirs) = match self.http.send(call).await {
            Ok(answer) => {
                let theirs = match answer.status {
                    StatusCode::INTERNAL_SERVER_ERROR => true,
                    StatusCode::BAD_GATEWAY | StatusCode::GATEWAY_TIMEOUT => several,
                    _ => return Ok(answer),
                };
                (format!("Plex answered {}", answer.status.as_u16()), theirs)
            }
            Err(err @ OutsideError::TooLarge { .. }) => return Err(PlexError::Unreadable(err.to_string())),
            Err(err) => (err.to_string(), several || !err.is_network_failure()),
        };
        if theirs && self.identity().await.is_ok() {
            Err(PlexError::Unreadable(why))
        } else {
            Err(PlexError::Unreachable(why))
        }
    }

    /// The video playlists of the person `token` is.
    pub async fn playlists(&self, token: &Secret) -> Result<Vec<Item>, PlexError> {
        self.all_of(token, "playlists?playlistType=video").await
    }

    /// What a playlist holds now, in its order.
    pub async fn playlist_items(&self, token: &Secret, key: &str) -> Result<Vec<Item>, PlexError> {
        self.all_of(token, &format!("playlists/{}/items", encode(key))).await
    }

    /// A page of `account`'s plays in the server's history, newest first,
    /// those watched after `since` and at or before `before` (seconds
    /// since 1970) where there are those: up to [`PAGE`] from `start`,
    /// with how many there are.
    pub async fn plays(
        &self,
        token: &Secret,
        account: i64,
        since: Option<i64>,
        before: Option<i64>,
        start: u32,
    ) -> Result<(Vec<Play>, u32), PlexError> {
        // As python-plexapi asks: `viewedAt>` is watched after, and
        // `viewedAt<` at or before.
        let mut path = format!("status/sessions/history/all?sort=viewedAt%3Adesc&accountID={account}");
        if let Some(since) = since {
            path.push_str(&format!("&viewedAt%3E={since}"));
        }
        if let Some(before) = before {
            path.push_str(&format!("&viewedAt%3C={before}"));
        }
        let mut call = self.call(&path, token)?;
        call.headers.insert("X-Plex-Container-Start", start.into());
        call.headers.insert("X-Plex-Container-Size", PAGE.into());
        let page: Container<Plays> = read_json(self.http.send(call).await?)?;
        let mut page = page.media_container;
        page.metadata.truncate(PAGE as usize);
        let got = page.metadata.len() as u32;
        // Without a total, a full page means there may be more.
        let total = page.total_size.unwrap_or(if got >= PAGE { u32::MAX } else { start + got });
        Ok((page.metadata, total))
    }

    /// The server's devices, which plays name by id.
    pub async fn devices(&self, token: &Secret) -> Result<Vec<Device>, PlexError> {
        let devices: Container<Devices> = read_json(self.http.send(self.call("devices", token)?).await?)?;
        let mut devices = devices.media_container.device;
        devices.truncate(ITEMS_AT_MOST as usize);
        Ok(devices)
    }

    /// The DVR's recording rules.
    pub async fn subscriptions(&self, token: &Secret) -> Result<Vec<Subscription>, PlexError> {
        let call = self.call("media/subscriptions", token)?;
        let subscriptions: Container<Subscriptions> = read_json(self.http.send(call).await?)?;
        let mut rules = subscriptions.media_container.media_subscription;
        rules.truncate(PAGE as usize);
        Ok(rules)
    }

    /// A picture of an item's, by its path on the server (`/library/
    /// metadata/101/thumb/1700000000`): only on this server, at most
    /// [`PICTURE_AT_MOST`].
    pub async fn picture(&self, token: &Secret, path: &str) -> Result<Vec<u8>, PlexError> {
        let path = path.trim();
        if !path.starts_with('/') || path.starts_with("//") || path.contains('\\') {
            return Err(PlexError::Unreadable("a picture's address".to_owned()));
        }
        let url = self.base.join(&path[1..]).map_err(|_| PlexError::Unreadable("an address".to_owned()))?;
        if url.origin() != self.base.origin() {
            return Err(PlexError::Unreadable("a picture's address".to_owned()));
        }
        let mut call = Call::get(url).timeout(CALL_TIMEOUT).at_most(PICTURE_AT_MOST);
        headers(&mut call, &self.client_id, Some(token), "image/*");
        Ok(checked(self.item_answer(call, false).await?)?.body)
    }
}

/// Plex's own headers, and the token where there's one.
fn headers(call: &mut Call, client_id: &str, token: Option<&Secret>, accept_type: &'static str) {
    use reqwest::header::HeaderValue;
    let h = &mut call.headers;
    h.insert("X-Plex-Product", HeaderValue::from_static(PRODUCT));
    h.insert("X-Plex-Version", HeaderValue::from_static(env!("CARGO_PKG_VERSION")));
    if let Ok(id) = HeaderValue::from_str(client_id) {
        h.insert("X-Plex-Client-Identifier", id);
    }
    if let Some(token) = token
        && let Ok(mut value) = HeaderValue::from_str(token.expose())
    {
        value.set_sensitive(true);
        h.insert("X-Plex-Token", value);
    }
    accept(call, accept_type);
}

fn accept(call: &mut Call, accept_type: &'static str) {
    call.headers.insert(reqwest::header::ACCEPT, reqwest::header::HeaderValue::from_static(accept_type));
}

pub(crate) fn encode(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

fn checked(answer: integrations::Answer) -> Result<integrations::Answer, PlexError> {
    match answer.status {
        s if s.is_success() => Ok(answer),
        StatusCode::UNAUTHORIZED => Err(PlexError::Refused),
        StatusCode::FORBIDDEN => Err(PlexError::Forbidden),
        StatusCode::NOT_FOUND => Err(PlexError::NotFound),
        s if s.is_server_error() || s == StatusCode::TOO_MANY_REQUESTS => {
            Err(PlexError::Unreachable(format!("Plex answered {}", s.as_u16())))
        }
        s => Err(PlexError::Unreadable(format!("Plex answered {}", s.as_u16()))),
    }
}

fn read_json<T: DeserializeOwned>(answer: integrations::Answer) -> Result<T, PlexError> {
    let answer = checked(answer)?;
    serde_json::from_slice(&answer.body).map_err(|err| PlexError::Unreadable(err.to_string()))
}

/// `/api/users`' users: their ids, whether they're in the Home, their
/// filters, and whether the server's libraries are all theirs.
pub fn read_users(xml: &[u8], server: &str) -> Vec<UserFilters> {
    // Users, then the servers under each: read in order, so a server's
    // `allLibraries` goes to the user before it.
    let mut users: Vec<UserFilters> = Vec::new();
    let mut reader = quick_xml::Reader::from_reader(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let attributes: BTreeMap<String, String> = e
                    .attributes()
                    .filter_map(Result::ok)
                    .filter_map(|a| {
                        Some((
                            a.key.as_ref().to_owned(),
                            a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()?.into_owned(),
                        ))
                    })
                    .collect();
                match e.name().as_ref() {
                    "User" => {
                        let Some(id) = attributes.get("id").and_then(|v| v.parse().ok()) else { continue };
                        let filter = |k: &str| attributes.get(k).cloned().unwrap_or_default();
                        let home = attributes.get("home").is_some_and(|v| v == "1");
                        users.push(UserFilters {
                            id,
                            home,
                            movies: filter("filterMovies"),
                            television: filter("filterTelevision"),
                            music: filter("filterMusic"),
                            all_libraries: false,
                        });
                    }
                    "Server" => {
                        // Only the chosen server's: another of the owner's
                        // may share everything with them.
                        if let Some(user) = users.last_mut()
                            && attributes.get("machineIdentifier").is_some_and(|m| m == server)
                        {
                            user.all_libraries |= attributes.get("allLibraries").is_some_and(|v| v == "1");
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    users
}

/// `shared_servers`' shares: each user's id, and the library keys shared
/// with them.
pub fn read_shares(xml: &[u8]) -> BTreeMap<i64, Vec<String>> {
    let mut shares: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    let mut user = None;
    let mut reader = quick_xml::Reader::from_reader(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let attributes: BTreeMap<String, String> = e
                    .attributes()
                    .filter_map(Result::ok)
                    .filter_map(|a| {
                        Some((
                            a.key.as_ref().to_owned(),
                            a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()?.into_owned(),
                        ))
                    })
                    .collect();
                match e.name().as_ref() {
                    "SharedServer" => {
                        user = attributes.get("userID").and_then(|v| v.parse::<i64>().ok());
                        if let Some(id) = user {
                            shares.entry(id).or_default();
                        }
                    }
                    "Section" => {
                        if let (Some(id), Some(key)) = (user, attributes.get("key"))
                            && attributes.get("shared").is_some_and(|v| v == "1")
                        {
                            shares.entry(id).or_default().push(key.clone());
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    shares
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_items_can_be_skipped_but_timeouts_wait() {
        let host = "plex.invalid".to_owned();
        let large = OutsideError::TooLarge { host: host.clone(), at_most: ANSWER_AT_MOST };
        assert!(matches!(item_error(large), PlexError::Unreadable(_)));
        assert!(matches!(item_error(OutsideError::TimedOut { host }), PlexError::Unreachable(_)));
    }

    #[test]
    fn ids_are_read_from_plexs_tags_and_older_agents() {
        assert_eq!(provider_id("imdb://tt0111161").as_deref(), Some("imdb:tt0111161"));
        assert_eq!(provider_id("tmdb://278").as_deref(), Some("tmdb:278"));
        assert_eq!(provider_id("tvdb://81189").as_deref(), Some("tvdb:81189"));
        assert_eq!(provider_id("plex://movie/5d776b59ad5437001f79c6f8"), None);
        assert_eq!(provider_id("tmdb://27a8"), None, "not a TMDB id");
        assert_eq!(legacy_id("com.plexapp.agents.themoviedb://278?lang=en").as_deref(), Some("tmdb:278"));
        assert_eq!(legacy_id("com.plexapp.agents.imdb://tt0111161?lang=en").as_deref(), Some("imdb:tt0111161"));
        assert_eq!(legacy_id("com.plexapp.agents.thetvdb://81189/1/2?lang=en"), None, "an episode's");
        assert_eq!(legacy_episode("com.plexapp.agents.thetvdb://81189/1/2?lang=en"), Some(("tvdb:81189".into(), 1, 2)));
        assert_eq!(legacy_id("com.plexapp.agents.hama://anidb-1"), None);
    }

    #[test]
    fn a_title_has_one_id_of_each_provider() {
        let item = serde_json::json!({
            "ratingKey": "1", "title": "Arrival", "guid": "com.plexapp.agents.imdb://tt0000002?lang=en",
            "Guid": [{ "id": "tmdb://1" }, { "id": "tmdb://2" }, { "id": "imdb://tt0000001" }, { "id": "tmdb://1" }],
        });
        let item: Item = serde_json::from_value(item).unwrap();
        assert_eq!(item.ids(), ["tmdb:1", "imdb:tt0000001"]);
    }

    #[test]
    fn filters_and_shares_are_read_from_plexs_xml() {
        let users = br#"<MediaContainer><User id="7" title="Kid" home="1" filterMovies="label=Kids&amp;contentRating=G" filterTelevision="label!=Scary"><Server machineIdentifier="m" allLibraries="0"/></User><User id="9" title="Friend" home="0"><Server machineIdentifier="m" allLibraries="1"/><Server machineIdentifier="other" allLibraries="0"/></User><User id="10" title="Elsewhere" home="0"><Server machineIdentifier="other" allLibraries="1"/></User></MediaContainer>"#;
        let users = read_users(users, "m");
        assert_eq!(users.len(), 3);
        assert!(!users[2].all_libraries, "every library on another server isn't on this one");
        assert_eq!(
            (users[0].movies.as_str(), users[0].television.as_str()),
            ("label=Kids&contentRating=G", "label!=Scary")
        );
        assert!(users[0].home && !users[0].all_libraries && users[0].by_type_differ());
        // The same filter, its parts in another order and written another way.
        let same = UserFilters {
            movies: "contentRating=G%2CPG&label!=Scary".into(),
            television: "label!=Scary&contentRating=pg,G,G".into(),
            ..UserFilters::default()
        };
        assert!(!same.by_type_differ());
        // Labels differing past ASCII case are two, as the catalog has them.
        let apart = UserFilters {
            movies: "label=%C3%84rger".into(),
            television: "label=%C3%A4rger".into(),
            ..UserFilters::default()
        };
        assert!(apart.by_type_differ());
        assert!(!users[1].home && users[1].all_libraries);
        let shares = br#"<MediaContainer><SharedServer userID="7"><Section key="1" shared="1"/><Section key="2" shared="0"/></SharedServer></MediaContainer>"#;
        assert_eq!(read_shares(shares).get(&7), Some(&vec!["1".to_owned()]));
    }

    #[test]
    fn text_is_trimmed() {
        assert_eq!(trimmed(" A\u{7}B "), "AB");
        assert_eq!(trimmed(&"x".repeat(600)).len(), TEXT_AT_MOST);
    }

    #[test]
    fn plays_are_read_from_plexs_history() {
        let page: Container<Plays> = serde_json::from_str(
            r#"{"MediaContainer": {"size": 2, "Metadata": [
                {"historyKey": "/status/sessions/history/1234", "ratingKey": "101", "viewedAt": 1790000000,
                 "accountID": 1, "deviceID": 7, "librarySectionID": "1"},
                {"historyKey": "/status/sessions/history/../x", "ratingKey": 102, "viewedAt": "1790000001",
                 "accountID": "3", "librarySectionID": 2}
            ]}}"#,
        )
        .unwrap();
        let [first, second] = page.media_container.metadata.as_slice() else { panic!("two plays") };
        assert_eq!(first.id(), Some("1234"));
        assert_eq!((first.account_id, first.device_id, first.viewed_at), (Some(1), Some(7), Some(1_790_000_000)));
        assert_eq!((first.rating_key.as_deref(), first.section.as_deref()), (Some("101"), Some("1")));
        assert_eq!(second.id(), None, "an id that isn't one");
        assert_eq!((second.account_id, second.viewed_at, second.device_id), (Some(3), Some(1_790_000_001), None));
        assert_eq!((second.rating_key.as_deref(), second.section.as_deref()), (Some("102"), Some("2")));
    }
}
