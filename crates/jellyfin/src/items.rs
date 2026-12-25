//! Browsing (jellyfin.md#what-maps-to-what): the profile's movie and show
//! libraries as views, their movies and shows, a show's seasons and
//! episodes ([`crate::shows`]), an item with its media sources and the
//! profile's watch state, Continue Watching, Latest, and pictures.
//!
//! Movies, shows and episodes here are listed by the catalog's query, with
//! `/Items`' filters and sorts in it ([`crate::browse`]); seasons, missing
//! episodes and a show's children are gathered from their shows, filtered
//! and sorted here, and paged by `StartIndex` and `Limit`. Music comes with
//! phase 1c.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use catalog::{
    CopyToPlay, EpisodesOf, Having, Library, PeopleData, PersonDetail, ShowCounts, SortKey, WorkSummary, WorksSort,
};
use live::NameBounds;
use serde::Serialize;
use transcoder_api::{DynamicRange, MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::browse;
use crate::client::Q;
use crate::ids::{hex, parse};
use crate::live_tv::Asks;
use crate::play::Named;
use crate::shows::{self, Episode, Season, Tree};
use crate::users::iso;
use crate::{AsAsked, Caller, Jellyfin, JfError, JfResult, MaybeCaller};

/// Jellyfin counts time in ticks of 100 nanoseconds.
pub(crate) const TICKS_PER_MS: i64 = 10_000;
/// The most works a listing reads.
const WALK_AT_MOST: usize = 100_000;
/// The most items one answer lists.
pub(crate) const LIMIT_AT_MOST: usize = 2000;
/// What `/Items` filters on that only works have: channels and programs
/// never match it ([`of_works_only`]).
const WORKS_ONLY: &[&str] = &[
    "GenreIds",
    "PersonIds",
    "Person",
    "PersonTypes",
    "Studios",
    "StudioIds",
    "Tags",
    "AlbumIds",
    "ArtistIds",
    "MinCommunityRating",
    "MinCriticRating",
    "MinPremiereDate",
    "MaxPremiereDate",
    "HasSubtitles",
    "HasTrailer",
    "IsHd",
    "Is4K",
    "VideoTypes",
    "SeriesStatus",
];
/// Continue Watching's length, unless `Limit` says.
const RESUME: usize = 50;
/// Latest's length, unless `Limit` says, and its most.
const LATEST: usize = 20;
const LATEST_AT_MOST: usize = 100;
/// The newest episodes of a library Latest reads to group by show.
const LATEST_EPISODES_READ: u32 = 500;

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userviews", get(views))
        .route("/users/{user}/views", get(user_views))
        .route("/userviews/groupingoptions", get(grouping_options))
        .route("/users/{user}/groupingoptions", get(grouping_options))
        .route("/library/virtualfolders", get(virtual_folders))
        .route("/library/mediafolders", get(media_folders))
        .route("/items", get(items))
        .route("/users/{user}/items", get(user_items))
        .route("/items/{id}", get(item).delete(delete_item))
        .route("/users/{user}/items/{id}", get(user_item))
        .route("/useritems/resume", get(resume))
        .route("/users/{user}/items/resume", get(user_resume))
        .route("/items/latest", get(latest))
        .route("/users/{user}/items/latest", get(user_latest))
        .route("/items/{id}/specialfeatures", get(empty_array))
        .route("/users/{user}/items/{id}/specialfeatures", get(empty_array))
        .route("/items/{id}/localtrailers", get(empty_array))
        .route("/users/{user}/items/{id}/localtrailers", get(empty_array))
        .route("/items/{id}/thememedia", get(empty_array))
        // Nothing plays before a title.
        .route("/items/{id}/intros", get(crate::recordings::none))
        .route("/users/{user}/items/{id}/intros", get(crate::recordings::none))
        .route("/items/{id}/ancestors", get(ancestors))
        .route("/items/{id}/images/{kind}", get(image).head(image))
        .route("/items/{id}/images/{kind}/{index}", get(image_at).head(image_at))
        .route("/persons/{name}/images/{kind}", get(named_image).head(named_image))
        .route("/persons/{name}/images/{kind}/{index}", get(named_image_at).head(named_image_at))
}

/// Jellyfin's list answer.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct QueryResult<T> {
    items: Vec<T>,
    total_record_count: usize,
    start_index: usize,
}

impl<T> QueryResult<T> {
    pub(crate) fn new(items: Vec<T>, total_record_count: usize, start_index: usize) -> Self {
        Self { items, total_record_count, start_index }
    }

    /// The same page, of what `to` makes of each item.
    pub(crate) fn map<U>(self, to: impl FnMut(T) -> U) -> QueryResult<U> {
        QueryResult::new(self.items.into_iter().map(to).collect(), self.total_record_count, self.start_index)
    }

    pub(crate) fn all(items: Vec<T>) -> Self {
        Self { total_record_count: items.len(), items, start_index: 0 }
    }

    /// Its items, and how many there are in all.
    pub(crate) fn into_parts(self) -> (Vec<T>, usize) {
        (self.items, self.total_record_count)
    }
}

/// What the profile's watch state on an item is, as apps read it.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UserData {
    playback_position_ticks: i64,
    play_count: i64,
    is_favorite: bool,
    played: bool,
    key: String,
    item_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_played_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    played_percentage: Option<f64>,
    /// A show's or season's episodes here not yet watched.
    #[serde(skip_serializing_if = "Option::is_none")]
    unplayed_item_count: Option<i64>,
    /// The profile's own rating, 1 to 10.
    #[serde(skip_serializing_if = "Option::is_none")]
    rating: Option<f64>,
    /// The rating as a like (7 and above) or a dislike.
    #[serde(skip_serializing_if = "Option::is_none")]
    likes: Option<bool>,
}

impl UserData {
    /// With the profile's own marks on the work: in My List (a
    /// favorite), and its rating (jellyfin.md, My List and Rating).
    pub(crate) fn with_own(mut self, data: Option<&PeopleData>) -> Self {
        self.is_favorite = data.is_some_and(|d| d.listed.is_some());
        let rating = data.and_then(|d| d.rating);
        self.rating = rating.map(|r| r as f64);
        self.likes = rating.map(|r| r >= LIKED_FROM);
        self
    }
}

/// The rating a like is kept as (jellyfin.md, Rating).
pub(crate) const LIKE: i64 = 10;
/// The rating a dislike is kept as.
pub(crate) const DISLIKE: i64 = 2;
/// The least rating read as a like.
pub(crate) const LIKED_FROM: i64 = 7;

impl UserData {
    /// Whether apps read it as played: a show or a season by its episodes.
    pub(crate) fn played(&self) -> bool {
        self.played
    }
}

/// `work`'s user data as an item of it carries: a show's and a season's
/// played by their episodes, with the profile's My List and rating.
pub(crate) async fn item_user_data(jellyfin: &Jellyfin, caller: &Caller, work: Uuid) -> JfResult<UserData> {
    let found = named(jellyfin, caller, &[work]).await?;
    let item = build(jellyfin, caller, found, Fields::default()).await?.into_iter().next().ok_or(JfError::NotFound)?;
    item.user_data.ok_or(JfError::NotFound)
}

/// An item as Jellyfin lists it. Fields without a value are left out.
#[derive(Serialize, Debug, Clone, Default)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Item {
    name: String,
    server_id: String,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    date_created: Option<String>,
    can_delete: bool,
    can_download: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    sort_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    premiere_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    production_year: Option<i64>,
    /// A person's death.
    #[serde(skip_serializing_if = "Option::is_none")]
    end_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    taglines: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    official_rating: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    community_rating: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    genres: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    genre_items: Option<Vec<NameId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    studios: Option<Vec<NameId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    people: Option<Vec<Person>>,
    /// A person's birthplace.
    #[serde(skip_serializing_if = "Option::is_none")]
    production_locations: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_ids: Option<BTreeMap<&'static str, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_time_ticks: Option<i64>,
    /// A show's: `Continuing` or `Ended`.
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<&'static str>,
    is_folder: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<String>,
    #[serde(rename = "Type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    collection_type: Option<&'static str>,
    media_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    location_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    video_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    play_access: Option<&'static str>,
    /// A season's number, or an episode's in its season.
    #[serde(skip_serializing_if = "Option::is_none")]
    index_number: Option<i64>,
    /// The last number a double episode's file holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    index_number_end: Option<i64>,
    /// An episode's season's number: 0 for specials.
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_index_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    season_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    season_name: Option<String>,
    /// A show's seasons, or a season's episodes, here.
    #[serde(skip_serializing_if = "Option::is_none")]
    child_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_data: Option<UserData>,
    image_tags: BTreeMap<&'static str, String>,
    pub(crate) backdrop_image_tags: Vec<String>,
    /// A season's or an episode's show's pictures, by its id.
    #[serde(skip_serializing_if = "Option::is_none")]
    series_primary_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_thumb_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_backdrop_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_backdrop_image_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_logo_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_logo_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_thumb_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_thumb_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    primary_image_aspect_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_sources: Option<Vec<MediaSource>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_streams: Option<Vec<Stream>>,
    /// Seek previews by media source id, then width (jellyfin.md#trickplay):
    /// left out when none are made.
    #[serde(skip_serializing_if = "Option::is_none")]
    trickplay: Option<BTreeMap<String, BTreeMap<String, TrickplayInfo>>>,
    /// An entry's own id in a playlist, which Move and Remove name.
    #[serde(skip_serializing_if = "Option::is_none")]
    playlist_item_id: Option<String>,
}

/// A folder of works that isn't a library: the Collections and Playlists
/// views, a box set, a playlist (jellyfin.md#collections-and-playlists).
pub(crate) struct Folder<'a> {
    pub(crate) id: Uuid,
    pub(crate) name: String,
    /// `CollectionFolder`, `ManualPlaylistsFolder`, `BoxSet` or `Playlist`.
    pub(crate) kind: &'static str,
    pub(crate) collection_type: Option<&'static str>,
    pub(crate) media_type: &'static str,
    pub(crate) overview: Option<String>,
    pub(crate) parent: Option<Uuid>,
    pub(crate) children: Option<i64>,
    /// Its cover's picture: for its shape, and its tag unless `poster_tag`
    /// says another (a composed cover's, keyed for the item).
    pub(crate) poster: Option<&'a catalog::Picture>,
    pub(crate) poster_tag: Option<String>,
    pub(crate) created: Option<i64>,
}

impl Folder<'_> {
    pub(crate) fn item(self, jellyfin: &Jellyfin) -> Item {
        let id = hex(self.id);
        let mut image_tags = BTreeMap::new();
        let primary = self.poster_tag.or_else(|| self.poster.map(|p| tag(&p.hash)));
        insert(&mut image_tags, "Primary", primary);
        let primary_image_aspect_ratio = self.poster.and_then(|p| aspect(Some(p)));
        let user_data = self.children.map(|n| folder_data(&id, n, 0));
        Item {
            sort_name: Some(catalog::sort_title(&self.name)),
            name: self.name,
            server_id: jellyfin.server_id(),
            etag: Some(id.clone()),
            date_created: self.created.map(iso),
            id,
            overview: self.overview,
            is_folder: true,
            parent_id: self.parent.map(hex),
            kind: self.kind,
            collection_type: self.collection_type,
            media_type: self.media_type,
            location_type: Some("FileSystem"),
            play_access: Some("Full"),
            child_count: self.children,
            user_data,
            image_tags,
            primary_image_aspect_ratio,
            ..Item::default()
        }
    }
}

impl Item {
    /// Whether it has a picture of one of the catalog's `kinds`.
    pub(crate) fn has_picture(&self, kinds: &[String]) -> bool {
        kinds.iter().any(|kind| match kind.as_str() {
            "poster" => self.image_tags.contains_key("Primary"),
            "backdrop" => !self.backdrop_image_tags.is_empty(),
            _ => false,
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn media_type(&self) -> &'static str {
        self.media_type
    }

    /// Where a collection, a box set or a playlist is by `sort`: all of
    /// them alike but by name and by when they were made.
    pub(crate) fn sort_key(&self, sort: WorksSort) -> SortKey {
        let key = match sort {
            WorksSort::Name => self.sort_name.as_ref(),
            WorksSort::Added => self.date_created.as_ref(),
            _ => None,
        };
        key.map_or(SortKey::Null, |key| SortKey::Text(key.clone()))
    }

    /// The item's id, as apps are given it.
    pub(crate) fn hex_id(&self) -> &str {
        &self.id
    }

    /// The item as a playlist's entry `entry`.
    pub(crate) fn in_playlist(mut self, entry: Uuid) -> Self {
        self.playlist_item_id = Some(hex(entry));
        self
    }
}

/// A set of seek previews (`TrickplayInfoDto`): one thumbnail's pixels,
/// a sheet's columns and rows, the thumbnails in all, the milliseconds
/// between them, and the bits a second the sheets take over the time they
/// cover (Jellyfin's largest sheet's, here the whole set's).
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct TrickplayInfo {
    pub(crate) width: i64,
    pub(crate) height: i64,
    pub(crate) tile_width: i64,
    pub(crate) tile_height: i64,
    pub(crate) thumbnail_count: i64,
    pub(crate) interval: i64,
    pub(crate) bandwidth: i64,
}

impl TrickplayInfo {
    /// As Jellyfin gives a set made: its bandwidth from the set's bytes
    /// over its time (only the whole set's are kept).
    pub(crate) fn of(set: &catalog::PreviewSet) -> Self {
        // Jellyfin's is the largest sheet's bits over the time it covers;
        // only the set's bytes are kept, so the set's over its time, which
        // a part-filled last sheet doesn't lower.
        let seconds = (set.interval_ms as f64 / 1000.0) * set.held() as f64;
        let bandwidth = if seconds > 0.0 { (set.bytes as f64 * 8.0 / seconds).ceil() as i64 } else { 0 };
        Self {
            width: set.width,
            height: set.height,
            tile_width: set.columns,
            tile_height: set.rows,
            thumbnail_count: set.held(),
            interval: set.interval_ms,
            bandwidth,
        }
    }
}

/// A name and its id (`NameGuidPair`).
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct NameId {
    name: String,
    id: String,
}

impl NameId {
    /// The genre or studio (`kind`) `name`, with its id.
    pub(crate) fn new(jellyfin: &Jellyfin, kind: &str, name: &str) -> Self {
        Self { name: name.to_owned(), id: jellyfin.name_id(kind, name) }
    }
}

/// Someone credited in a work (`BaseItemPerson`).
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Person {
    name: String,
    id: String,
    /// Whom they play, or what they did.
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(rename = "Type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    primary_image_tag: Option<String>,
}

/// A credit's role as Jellyfin's `PersonKind`, and its role's words for
/// crew.
fn person_kind(role: &str) -> (&'static str, Option<&'static str>) {
    match role {
        "cast" => ("Actor", None),
        "guest" | "guest_star" => ("GuestStar", None),
        "director" => ("Director", Some("Director")),
        "writer" => ("Writer", Some("Writer")),
        "producer" => ("Producer", Some("Producer")),
        "creator" => ("Creator", Some("Creator")),
        "composer" => ("Composer", Some("Composer")),
        "author" => ("Author", Some("Author")),
        "editor" => ("Editor", Some("Editor")),
        _ => ("Unknown", None),
    }
}

/// The fields `Fields` asks for beyond those every item has.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Fields {
    pub(crate) sources: bool,
    pub(crate) trickplay: bool,
    genres: bool,
    studios: bool,
    people: bool,
    taglines: bool,
}

impl Fields {
    pub(crate) fn of(q: &Q) -> Self {
        let asked = q.list("Fields");
        let has = |name: &str| asked.iter().any(|f| f.eq_ignore_ascii_case(name));
        Self {
            sources: has("MediaSources"),
            trickplay: has("Trickplay"),
            genres: has("Genres"),
            studios: has("Studios"),
            people: has("People"),
            taglines: has("Taglines"),
        }
    }

    /// Every field, as an item opened by its id has.
    pub(crate) fn all() -> Self {
        Self { sources: true, trickplay: true, genres: true, studios: true, people: true, taglines: true }
    }
}

/// A copy of a work as a media source.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct MediaSource {
    pub(crate) protocol: &'static str,
    pub(crate) id: String,
    pub(crate) path: String,
    #[serde(rename = "Type")]
    pub(crate) kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) container: Option<String>,
    pub(crate) size: i64,
    pub(crate) name: String,
    pub(crate) is_remote: bool,
    pub(crate) e_tag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) run_time_ticks: Option<i64>,
    pub(crate) read_at_native_framerate: bool,
    pub(crate) ignore_dts: bool,
    pub(crate) ignore_index: bool,
    pub(crate) gen_pts_input: bool,
    pub(crate) supports_transcoding: bool,
    pub(crate) supports_direct_stream: bool,
    pub(crate) supports_direct_play: bool,
    pub(crate) is_infinite_stream: bool,
    pub(crate) requires_opening: bool,
    pub(crate) requires_closing: bool,
    pub(crate) requires_looping: bool,
    pub(crate) supports_probing: bool,
    pub(crate) video_type: &'static str,
    pub(crate) media_streams: Vec<Stream>,
    pub(crate) media_attachments: [(); 0],
    pub(crate) formats: [(); 0],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bitrate: Option<i64>,
    pub(crate) required_http_headers: BTreeMap<String, String>,
    pub(crate) transcoding_sub_protocol: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) transcoding_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) transcoding_container: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) default_audio_stream_index: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) default_subtitle_stream_index: Option<i64>,
}

/// A track of a media source.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Stream {
    #[serde(rename = "Type")]
    pub(crate) kind: &'static str,
    pub(crate) index: i64,
    codec: String,
    /// FFprobe's name for its codec, which playback's profiles use.
    #[serde(skip)]
    pub(crate) probe_codec: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    display_title: String,
    is_default: bool,
    is_forced: bool,
    is_hearing_impaired: bool,
    is_interlaced: bool,
    pub(crate) is_external: bool,
    pub(crate) is_text_subtitle_stream: bool,
    pub(crate) supports_external_stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    level: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bit_rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bit_depth: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    real_frame_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    average_frame_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pixel_format: Option<String>,
    video_range: &'static str,
    video_range_type: &'static str,
    audio_spatial_format: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_layout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sample_rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) delivery_method: Option<&'static str>,
    #[serde(rename = "DeliveryUrl", skip_serializing_if = "Option::is_none")]
    pub(crate) delivery_url: Option<String>,
}

/// A library kind's Jellyfin `CollectionType`: movies and shows so far.
/// Music and videos come with phase 1c.
fn collection_type(kind: &str) -> Option<&'static str> {
    match kind {
        "movies" => Some("movies"),
        "shows" => Some("tvshows"),
        _ => None,
    }
}

/// The views: the movie and show libraries the profile sees, as
/// Jellyfin's `CollectionFolder`s.
pub(crate) async fn libraries(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<Library>> {
    let seen = jellyfin.inner.catalog.libraries_seen(&caller.limits.access).await?;
    Ok(seen.into_iter().filter(|l| collection_type(&l.kind).is_some()).collect())
}

/// [`libraries`], in the profile's order: its own, else the shared one.
pub(crate) async fn libraries_in_order(
    jellyfin: &Jellyfin,
    profile: Uuid,
    access: &catalog::Access,
) -> JfResult<Vec<catalog::ProfileLibrary>> {
    let listed = jellyfin.inner.catalog.profile_libraries(profile).await?.into_iter();
    Ok(listed.filter(|l| access.sees_library(l.library.id) && collection_type(&l.library.kind).is_some()).collect())
}

/// [`libraries`], sorted by name.
async fn libraries_by_name(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<Library>> {
    let mut libraries = libraries(jellyfin, caller).await?;
    libraries.sort_by_cached_key(|library| library.name.to_lowercase());
    Ok(libraries)
}

fn view(jellyfin: &Jellyfin, library: &Library) -> Item {
    Item {
        name: library.name.clone(),
        server_id: jellyfin.server_id(),
        id: hex(library.id),
        etag: Some(hex(library.id)),
        sort_name: Some(library.name.to_lowercase()),
        is_folder: true,
        kind: "CollectionFolder",
        collection_type: collection_type(&library.kind),
        media_type: "Unknown",
        location_type: Some("FileSystem"),
        play_access: Some("Full"),
        ..Item::default()
    }
}

/// A user id in a path must be the token's profile's.
pub(crate) fn check_user(caller: &Caller, user: &str) -> JfResult<()> {
    if parse(user) == Some(caller.token.profile) { Ok(()) } else { Err(JfError::NotFound) }
}

/// `/UserViews`: the profile's libraries, in its order, then the views.
async fn views(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let libraries = libraries_in_order(&jellyfin, caller.token.profile, &caller.limits.access).await?;
    let mut items: Vec<Item> = libraries.iter().map(|l| view(&jellyfin, &l.library)).collect();
    items.extend(crate::lists::views(&jellyfin, &caller).await?);
    // Live TV's trouble (said by `has_live`) leaves the libraries listed.
    if crate::live_tv::has_live(&jellyfin, &caller).await.unwrap_or(false) {
        items.push(live_view(&jellyfin).await);
    }
    Ok(Json(QueryResult::all(items)))
}

/// Live TV's view, where apps open it from (jellyfin.md#live-tv).
async fn live_view(jellyfin: &Jellyfin) -> Item {
    let id = hex(crate::live_tv::view_id(jellyfin));
    let name = i18n::Text::new("jellyfin.liveTv").render(jellyfin.language(None).await);
    Item {
        sort_name: Some(name.to_lowercase()),
        name,
        server_id: jellyfin.server_id(),
        etag: Some(id.clone()),
        id,
        is_folder: true,
        kind: "UserView",
        collection_type: Some("livetv"),
        media_type: "Unknown",
        location_type: Some("Virtual"),
        play_access: Some("Full"),
        ..Item::default()
    }
}

async fn user_views(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    check_user(&caller, &user)?;
    views(State(jellyfin), caller, q).await
}

/// The libraries Infuse checks when opening its home screen.
async fn grouping_options(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    user: Option<Path<String>>,
    q: Q,
) -> JfResult<Json<Vec<NameId>>> {
    if let Some(Path(user)) = user {
        check_user(&caller, &user)?;
    }
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let libraries = libraries_by_name(&jellyfin, &caller).await?;
    Ok(Json(libraries.into_iter().map(|library| NameId { name: library.name, id: hex(library.id) }).collect()))
}

/// `/Library/MediaFolders`: the libraries, sorted by name, which tools that
/// offer a choice of them ask for (LatestArr). Jellyfin lists every library
/// there to its administrators; a token here is one profile's, so it lists
/// the libraries that profile may open, as `/UserViews` does, and no folders
/// on disk. Jellyfin leaves hidden folders out before `isHidden` filters,
/// so `isHidden=true` finds none there, and none here.
async fn media_folders(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if q.flag("isHidden") == Some(true) {
        return Ok(Json(QueryResult::all(Vec::new())));
    }
    let libraries = libraries_by_name(&jellyfin, &caller).await?;
    Ok(Json(QueryResult::all(libraries.iter().map(|l| view(&jellyfin, l)).collect())))
}

/// Infuse probes this administrator endpoint when opening a library.
async fn virtual_folders(_caller: Caller) -> JfError {
    JfError::Forbidden
}

/// A work as a listing has it.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub(crate) id: Uuid,
    /// The catalog's: `movie`, `show`, `season` or `episode`.
    pub(crate) kind: String,
    pub(crate) title: String,
    /// Its sort name, as apps are told it.
    pub(crate) sort_title: String,
    /// What it's sorted by: its sort title, or a season's or an episode's
    /// place in its show.
    pub(crate) sort_key: String,
    pub(crate) year: Option<i64>,
    pub(crate) library: Option<Uuid>,
    /// A season's place in its show, and an episode's.
    pub(crate) season: Option<Season>,
    pub(crate) episode: Option<Episode>,
    /// A show standing for this many of its newest episodes (Latest).
    pub(crate) count: Option<i64>,
    /// The version it was asked for as, by its media source's id: its first
    /// source, whose length and file are the item's.
    pub(crate) version: Option<Uuid>,
}

impl Listed {
    pub(crate) fn of(summary: WorkSummary, library: Option<Uuid>) -> Self {
        Self {
            id: summary.id,
            kind: summary.kind,
            title: summary.title,
            sort_key: summary.sort_title.clone(),
            sort_title: summary.sort_title,
            year: summary.year,
            library,
            season: None,
            episode: None,
            count: None,
            version: None,
        }
    }

    /// The show it's of: its own id for a show.
    fn show(&self) -> Option<Uuid> {
        match self.kind.as_str() {
            "show" => Some(self.id),
            "season" => self.season.as_ref().map(|s| s.show),
            "episode" => self.episode.as_ref().map(|e| e.row.show),
            _ => None,
        }
    }

    /// What it's called, for a search: a double file's episode by its
    /// second's title too.
    fn titles(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.title).chain(self.episode.iter().flat_map(|e| &e.others)).map(String::as_str)
    }

    /// Its name as names are sorted: "The Matrix" is under M, and a movie or
    /// show its owner filed under another letter is under that.
    fn sort_name(&self) -> String {
        match self.kind.as_str() {
            "movie" | "show" => catalog::alike(&self.sort_title),
            _ => catalog::sort_title(&self.title),
        }
    }

    /// How near its titles are to `term`, for what the catalog has no names
    /// of ([`browse::nearest`]).
    fn nearest(&self, term: &str) -> SortKey {
        let sorted: Vec<String> = self.titles().map(catalog::sort_title).collect();
        catalog::nearest_key(&self.kind, self.titles().chain(sorted.iter().map(String::as_str)), term)
    }

    /// A season's or an episode's place in its show, specials first, as the
    /// catalog has it; none for a movie or a show.
    fn place(&self) -> Option<i64> {
        // More than a season has episodes, or a show seasons.
        const MANY: i64 = 1_000_000;
        match (&self.season, &self.episode) {
            (Some(season), _) => Some(season.number * MANY),
            (_, Some(episode)) => Some(episode.row.season_number * MANY + episode.row.number.unwrap_or(0)),
            _ => None,
        }
    }

    /// When it aired or was released, `YYYY-MM-DD`, where its listing
    /// knows.
    fn date(&self) -> Option<&str> {
        match (&self.season, &self.episode) {
            (Some(season), _) => season.date.as_deref(),
            (_, Some(episode)) => episode.row.date.as_deref(),
            _ => None,
        }
    }
}

/// The kinds the catalog's works can be listed as.
pub(crate) const LISTED_KINDS: &[&str] = &["movie", "show", "season", "episode"];

/// What `IncludeItemTypes` asks for, as the catalog's kinds: `None` for
/// everything, when it isn't there.
pub(crate) fn kinds(q: &Q) -> Option<Vec<&'static str>> {
    let asked = q.list("IncludeItemTypes");
    (!asked.is_empty()).then(|| catalog_kinds(&asked))
}

/// The kinds `ExcludeItemTypes` leaves out, which Jellyfin reads only
/// without `IncludeItemTypes`.
pub(crate) fn excluded(q: &Q) -> Vec<&'static str> {
    if q.list("IncludeItemTypes").is_empty() { catalog_kinds(&q.list("ExcludeItemTypes")) } else { Vec::new() }
}

/// Jellyfin's `types` as the catalog's kinds, those it has.
fn catalog_kinds(types: &[String]) -> Vec<&'static str> {
    types
        .iter()
        .filter_map(|t| match t.to_ascii_lowercase().as_str() {
            "movie" => Some("movie"),
            "series" => Some("show"),
            "season" => Some("season"),
            "episode" => Some("episode"),
            _ => None,
        })
        .collect()
}

/// The kinds of media Jellyfin sorts items by.
const MEDIA_TYPES: [&str; 5] = ["Unknown", "Video", "Audio", "Photo", "Book"];

/// The kind of media a work of `kind` is, as Jellyfin has it: a show or a
/// season only holds what plays.
fn media_of(kind: &str) -> &'static str {
    if is_folder(kind) { "Unknown" } else { "Video" }
}

/// Whether a work of `kind` holds others, as Jellyfin's folders do.
fn is_folder(kind: &str) -> bool {
    matches!(kind, "show" | "season")
}

/// What `MediaTypes` asks for, of the types Jellyfin knows: `None` for any,
/// when it isn't there or names none of them.
fn media_types(q: &Q) -> Option<Vec<String>> {
    let mut asked = q.list("MediaTypes");
    asked.retain(|t| MEDIA_TYPES.iter().any(|known| known.eq_ignore_ascii_case(t)));
    (!asked.is_empty()).then_some(asked)
}

/// Whether `MediaTypes` asks for items of `media`.
pub(crate) fn wants_media(q: &Q, media: &str) -> bool {
    media_types(q).is_none_or(|asked| asked.iter().any(|t| t.eq_ignore_ascii_case(media)))
}

/// The kinds asked for by `IncludeItemTypes` and `MediaTypes` together:
/// `None` for everything, when neither is there. For the routes that have
/// both; Jellyfin's others (`/Items/Latest`, `/Genres`) take no
/// `MediaTypes`.
pub(crate) fn kinds_of_media(q: &Q) -> Option<Vec<&'static str>> {
    let kinds = kinds(q);
    if media_types(q).is_none() {
        return kinds;
    }
    let mut kinds = kinds.unwrap_or_else(|| LISTED_KINDS.to_vec());
    kinds.retain(|kind| wants_media(q, media_of(kind)));
    Some(kinds)
}

/// The kinds to list for `q`, `whole` when it asks for none: seasons only
/// where `IncludeItemTypes` names them. Where shows are of the whole, so
/// are their episodes when it [`asks_episodes`].
pub(crate) fn listed_kinds(q: &Q, whole: &[&'static str]) -> Vec<&'static str> {
    let mut asked = kinds_of_media(q).unwrap_or_else(|| {
        let mut whole = whole.to_vec();
        if asks_episodes(q) && whole.contains(&"show") && !whole.contains(&"episode") {
            whole.push("episode");
        }
        whole
    });
    if q.list("IncludeItemTypes").is_empty() {
        let excluded = excluded(q);
        asked.retain(|k| *k != "season" && !excluded.contains(k));
    }
    // A show or a season is never begun itself, here.
    let folders = if Traits::of(q).resumable { Some(false) } else { of_folders(q) };
    asked.retain(|k| folders.is_none_or(|folders| is_folder(k) == folders));
    asked
}

/// Whether a filter keeps what a show's episodes can be and a show can't,
/// so that both are looked through: `Filters=IsNotFolder`, begun but not
/// finished (`IsResumable`), and of a season by its number
/// (`ParentIndexNumber`).
pub(crate) fn asks_episodes(q: &Q) -> bool {
    of_folders(q) == Some(false)
        || Traits::of(q).resumable
        || q.get("ParentIndexNumber").is_some_and(|v| !v.trim().is_empty())
}

/// Whether `Filters` asks for what holds other items (`IsFolder`), or for
/// what doesn't (`IsNotFolder`).
pub(crate) fn of_folders(q: &Q) -> Option<bool> {
    let filters = q.list("Filters");
    let has = |name: &str| filters.iter().any(|f| f.eq_ignore_ascii_case(name));
    if has("IsNotFolder") { Some(false) } else { has("IsFolder").then_some(true) }
}

/// Of the `kinds` a library's works are gathered for, those that can be
/// what `IsMissing=true` asks for: its seasons with nothing here, as its
/// episodes are read only where they are. No library is read for the rest.
fn gathered_kinds<'a>(q: &Q, kinds: &'a [&'static str]) -> &'a [&'static str] {
    match (q.flag("IsMissing"), kinds.contains(&"season")) {
        (Some(true), true) => &["season"],
        (Some(true), false) => &[],
        _ => kinds,
    }
}

/// Whether `/Items` with no `ParentId` looks for titles in every library,
/// rather than list the libraries (jellyfin.md#browsing): with `Recursive`,
/// or, as in Jellyfin 12 (`InternalItemsQuery.HasFilters`), with a filter.
/// Only one that's applied here counts: the rest would list everything.
/// `MaxOfficialRating` alone doesn't, there as here.
fn searches(q: &Q) -> bool {
    q.flag("Recursive") == Some(true)
        || kinds_of_media(q).is_some()
        || filters(q)
        || browse::having_of(q).is_none_or(|h| Having { age_at_most: None, ..h } != Having::default())
}

/// Whether `q` has a filter applied here, its kinds and those of
/// [`browse::having_of`] apart.
fn filters(q: &Q) -> bool {
    filters_titles(q)
        || of_folders(q).is_some()
        || !q.list("ExcludeItemTypes").is_empty()
        || q.flag("IsMissing").is_some()
}

/// Whether `q` has a filter of [`filters`] on more than what kind of item
/// a title is and whether it's here.
pub(crate) fn filters_titles(q: &Q) -> bool {
    Traits::of(q).any()
        || query_only(q)
        || ["Years", "ExcludeItemIds"].iter().any(|name| !q.list(name).is_empty())
        || ["IsMovie", "IsSeries"].iter().any(|name| q.flag(name).is_some())
        || search_term(q).is_some()
        || name_bounds(q) != NameBounds::default()
}

/// Live TV's kinds of items as `/Items` names them, `tvchannel` and
/// `program`, by each name Jellyfin has for them: `None` for other types.
pub(crate) fn live_kind(item_type: &str) -> Option<&'static str> {
    match item_type.to_ascii_lowercase().as_str() {
        "tvchannel" | "livetvchannel" => Some("tvchannel"),
        "program" | "livetvprogram" | "tvprogram" => Some("program"),
        _ => None,
    }
}

fn wants(kinds: Option<&[&str]>, kind: &str) -> bool {
    kinds.is_none_or(|k| k.contains(&kind))
}

/// The top-level works of `library`, by sort title, up to
/// [`WALK_AT_MOST`]. In one page: each page reads the whole library's
/// sort keys.
async fn walk(jellyfin: &Jellyfin, caller: &Caller, library: Uuid, into: &mut Vec<Listed>) -> JfResult<()> {
    let limit = u32::try_from(WALK_AT_MOST).unwrap_or(u32::MAX);
    let page = jellyfin.inner.catalog.library_works(&caller.limits.access, library, None, limit, false).await?;
    into.extend(page.items.into_iter().map(|w| Listed::of(w, Some(library))));
    Ok(())
}

/// Every season of every show in `shows`, as listed.
async fn seasons_of(jellyfin: &Jellyfin, caller: &Caller, shows: &[Listed], into: &mut Vec<Listed>) -> JfResult<()> {
    for show in shows.iter().filter(|s| s.kind == "show") {
        if into.len() >= WALK_AT_MOST {
            break;
        }
        if let Some(tree) = shows::tree(jellyfin, caller, show.id).await? {
            into.extend(tree.seasons());
        }
    }
    Ok(())
}

/// The episodes with a copy in `library`, of every show, as listed.
async fn library_episodes(jellyfin: &Jellyfin, caller: &Caller, library: Uuid) -> JfResult<Vec<Listed>> {
    let rows =
        jellyfin.inner.catalog.episodes(&caller.limits.access, EpisodesOf::Library(library), false, None).await?;
    Ok(shows::fold(rows).iter().take(WALK_AT_MOST).map(shows::episode_listed).collect())
}

/// The works of `kinds` in a library, as `/Items` asks for them: a movie
/// library's movies, a show library's shows, and with `Recursive`, its
/// shows' seasons and episodes.
async fn library_works(
    jellyfin: &Jellyfin,
    caller: &Caller,
    library: &Library,
    kinds: &[&str],
    recursive: bool,
    into: &mut Vec<Listed>,
) -> JfResult<()> {
    if library.kind == "movies" {
        if kinds.contains(&"movie") {
            walk(jellyfin, caller, library.id, into).await?;
        }
        return Ok(());
    }
    let mut shows = Vec::new();
    let seasons = recursive && kinds.contains(&"season");
    if kinds.contains(&"show") || seasons {
        walk(jellyfin, caller, library.id, &mut shows).await?;
    }
    if seasons {
        seasons_of(jellyfin, caller, &shows, into).await?;
    }
    if kinds.contains(&"show") {
        into.append(&mut shows);
    }
    if recursive && kinds.contains(&"episode") {
        into.extend(library_episodes(jellyfin, caller, library.id).await?);
    }
    Ok(())
}

/// The children of a show or season (`ParentId`): a show's seasons, and
/// with `Recursive` its episodes too; a season's episodes.
async fn children(
    jellyfin: &Jellyfin,
    caller: &Caller,
    parent: &Listed,
    kinds: Option<&[&str]>,
    recursive: bool,
    into: &mut Vec<Listed>,
) -> JfResult<()> {
    match parent.kind.as_str() {
        "show" => {
            let Some(tree) = shows::tree(jellyfin, caller, parent.id).await? else { return Ok(()) };
            if wants(kinds, "season") {
                into.extend(tree.seasons());
            }
            if recursive && wants(kinds, "episode") {
                into.extend(tree.episodes.iter().map(shows::episode_listed));
            }
        }
        "season" => {
            let Some(show) = parent.show() else { return Ok(()) };
            let Some(tree) = shows::tree(jellyfin, caller, show).await? else { return Ok(()) };
            if wants(kinds, "episode") {
                into.extend(tree.episodes.iter().filter(|e| e.row.season == parent.id).map(shows::episode_listed));
            }
        }
        _ => {}
    }
    Ok(())
}

/// The works `ids` names that the caller sees, in that order, as listed.
/// A season or an episode is found through its show, whose access is
/// theirs: one with nothing here has no library of its own.
pub(crate) async fn named(jellyfin: &Jellyfin, caller: &Caller, ids: &[Uuid]) -> JfResult<Vec<Listed>> {
    let catalog = &jellyfin.inner.catalog;
    let parents = catalog.parents(ids).await?;
    let others: Vec<Uuid> = ids.iter().filter(|id| !parents.contains_key(id)).copied().collect();
    let mut summaries = catalog.work_summaries(&caller.limits.access, &others).await?;
    let mut trees: HashMap<Uuid, Option<Tree>> = HashMap::new();
    let mut found = Vec::with_capacity(ids.len());
    let mut seen = HashSet::new();
    for id in ids.iter().filter(|id| seen.insert(**id)) {
        if let Some((_, show)) = parents.get(id) {
            if !trees.contains_key(show) {
                let tree = shows::tree(jellyfin, caller, *show).await?;
                trees.insert(*show, tree);
            }
            if let Some(Some(tree)) = trees.get(show)
                && let Some(listed) = tree.season_listed(*id).or_else(|| tree.episode_listed(*id))
            {
                found.push(listed);
            }
        } else if let Some(summary) = summaries.remove(id).filter(|w| LISTED_KINDS.contains(&w.kind.as_str())) {
            found.push(Listed::of(summary, None));
        }
    }
    Ok(found)
}

/// `/Items`: what a library holds (`ParentId`), a show's seasons or a
/// season's episodes (`ParentId` too), every library's (`Recursive`, or a
/// filter: [`searches`]), a genre's, a studio's or a person's (`ParentId`,
/// `GenreIds`, `StudioIds`, `PersonIds`), those named (`Ids`), or Live TV's
/// channels or programs (by their type, searched or not), or a search's of
/// several types ([`crate::mixed`]); the libraries without any of them.
///
/// Movies, shows and episodes here go through the catalog's query, with
/// their filters and sorts there ([`browse::query`]). Seasons, missing
/// episodes, a show's or a season's children and those named by `Ids` are
/// gathered from their shows and filtered here (`Filters`, `IsPlayed`,
/// `IsResumable`, `IsMissing`, `SearchTerm`, `NameStartsWith`,
/// `NameLessThan`, `NameStartsWithOrGreater`, `Years`, `IsMovie`,
/// `IsSeries`, `ExcludeItemIds`), sorted by [`browse::sorts_of`]'s sorts,
/// and paged by `StartIndex` and `Limit`; a filter the
/// catalog's query alone answers (`Genres`, `PersonIds` and the like)
/// keeps those named by `Ids` it keeps, and none of the others.
async fn items(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Response> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    if let Some(answer) = browse::live_items(&jellyfin, &caller, &q).await? {
        return Ok(answer);
    }
    if let Some(answer) = crate::lists::items(&jellyfin, &caller, &q).await? {
        return Ok(answer);
    }
    if let Some(found) = crate::mixed::search(&jellyfin, &caller, &q).await? {
        return Ok(Json(found).into_response());
    }
    Ok(Json(found(&jellyfin, &caller, &q).await?).into_response())
}

/// What [`items`] finds but Live TV's lists and collections, box sets and
/// playlists.
pub(crate) async fn found(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> JfResult<QueryResult<Listing>> {
    let kinds = kinds_of_media(q);
    let kinds = kinds.as_deref();
    let recursive = q.flag("Recursive") == Some(true);
    let libraries = libraries(jellyfin, caller).await?;
    let mut works: Vec<Listed> = Vec::new();
    let mut ids: Vec<Uuid> = Vec::new();
    let mut live = HashMap::new();
    if !q.list("Ids").is_empty() {
        let asked = q.list("Ids").into_iter().filter_map(|id| jellyfin.item_named(caller.token.id, &id));
        let asked: Vec<Named> = asked.take(LIMIT_AT_MOST).collect();
        ids = asked.iter().map(|item| item.id).collect();
        // In the order asked.
        works = named(jellyfin, caller, &ids).await?;
        for item in asked.iter().filter(|item| item.copy.is_some()) {
            if let Some(work) = works.iter_mut().find(|w| w.id == item.id && w.version.is_none()) {
                work.version = item.copy;
            }
        }
        // The rest may be Live TV's, if they're the kinds asked for and
        // nothing is asked of them they can't be: a search, or what only
        // works have.
        let any = q.list("IncludeItemTypes").is_empty();
        let types = q.list(if any { "ExcludeItemTypes" } else { "IncludeItemTypes" });
        let said: Vec<&str> = types.iter().filter_map(|t| live_kind(t)).collect();
        let kinds: Vec<&str> = ["tvchannel", "program"].into_iter().filter(|kind| said.contains(kind) != any).collect();
        let rest: Vec<Uuid> = ids.iter().filter(|id| !works.iter().any(|w| w.id == **id)).copied().collect();
        if q.get("SearchTerm").is_none()
            && !kinds.is_empty()
            && !rest.is_empty()
            && let Some(asks) = Asks::of(jellyfin, q).await?
        {
            live = crate::live_tv::named(jellyfin, caller, &rest, Fields::of(q).sources).await;
            live.retain(|_, item| live_kind(item.kind()).is_some_and(|kind| kinds.contains(&kind)) && asks.keep(item));
        }
    } else if let Some(parent) = q.get("ParentId") {
        let parent = parse(parent).ok_or(JfError::NotFound)?;
        if let Some(library) = libraries.iter().find(|l| l.id == parent) {
            // Item types search it, as in Jellyfin 12, unless `Recursive`
            // says not to.
            let recursive = q.flag("Recursive").unwrap_or_else(|| !q.list("IncludeItemTypes").is_empty());
            let top = if library.kind == "movies" { "movie" } else { "show" };
            let mut asked = listed_kinds(q, &[top]);
            // Its own works; searched, its shows' episodes too.
            if !recursive {
                asked.retain(|k| *k == top);
            }
            if browse::answers(q, &asked) {
                return browse::query(jellyfin, caller, q, asked, Some(vec![library.id]), None).await;
            }
            library_works(jellyfin, caller, library, gathered_kinds(q, &asked), recursive, &mut works).await?;
        } else if let Some(parent) = named(jellyfin, caller, &[parent]).await?.pop() {
            children(jellyfin, caller, &parent, kinds, recursive, &mut works).await?;
        } else if let Some(found) = browse::parent_of(jellyfin, caller, parent).await? {
            let asked = listed_kinds(q, &["movie", "show"]);
            if !browse::answers(q, &asked) {
                return Ok(paged(Vec::new(), q));
            }
            return browse::query(jellyfin, caller, q, asked, None, Some(&found)).await;
        }
    } else if searches(q) {
        let asked = listed_kinds(q, &["movie", "show"]);
        if browse::answers(q, &asked) {
            return browse::query(jellyfin, caller, q, asked, None, None).await;
        }
        for library in &libraries {
            library_works(jellyfin, caller, library, gathered_kinds(q, &asked), true, &mut works).await?;
        }
        let mut seen = HashSet::new();
        works.retain(|w| seen.insert(w.id));
    } else {
        let libraries = libraries_in_order(jellyfin, caller.token.profile, &caller.limits.access).await?;
        let items: Vec<Listing> = libraries.iter().map(|l| Listing::work(view(jellyfin, &l.library))).collect();
        // Every one, whatever `StartIndex` and `Limit` ask, as Jellyfin
        // answers: only its API document says they page this.
        let total = items.len();
        return Ok(QueryResult::new(items, total, start_index(q)));
    }
    gathered(jellyfin, caller, q, works, &ids, live).await
}

/// Whether `q` asks for what only works have, which no channel or program
/// does: a person, a studio, a label, a language, a date.
pub(crate) fn of_works_only(q: &Q) -> bool {
    // A flag asked false (`IsHd=false`) a channel meets.
    WORKS_ONLY.iter().any(|name| q.get(name).is_some_and(|v| !v.eq_ignore_ascii_case("false")))
        || !q.list("AudioLanguages").is_empty()
        || !subtitle_languages(q).is_empty()
        || q.flag("IsMissing") == Some(true)
        || !wants_media(q, "Video")
}

/// `SearchTerm` as names are compared, as much of it as Bosh's own search
/// takes: `None` when it's blank.
pub(crate) fn search_term(q: &Q) -> Option<String> {
    let term: String = q.get("SearchTerm")?.trim().chars().take(catalog::QUERY_AT_MOST).collect();
    Some(catalog::alike(&term)).filter(|t| !t.is_empty())
}

/// Where a sort name starts (`NameStartsWith`) and the names it's before
/// (`NameLessThan`) or from (`NameStartsWithOrGreater`), as sort names are
/// compared. A blank one asks nothing, as in Jellyfin.
pub(crate) fn name_bounds(q: &Q) -> NameBounds {
    bounds_by(q, catalog::sort_title, catalog::alike)
}

/// [`name_bounds`] as asked, which channels are kept by
/// ([`NameBounds::keep_channel`]).
pub(crate) fn channel_bounds(q: &Q) -> NameBounds {
    bounds_by(q, str::to_owned, str::to_owned)
}

fn bounds_by(q: &Q, start: fn(&str) -> String, other: fn(&str) -> String) -> NameBounds {
    let bound = |name: &str, key: fn(&str) -> String| q.get(name).map(|v| key(v.trim())).filter(|v| !v.is_empty());
    NameBounds {
        starts_with: bound("NameStartsWith", start),
        before: bound("NameLessThan", other),
        from: bound("NameStartsWithOrGreater", other),
    }
}

/// Whether a filter is asked for that only the catalog's query answers,
/// which keeps nothing of works gathered from their shows: one of
/// [`QUERY_ONLY`], or a genre as the guide judges programs (set false,
/// those keep everything).
pub(crate) fn query_only(q: &Q) -> bool {
    QUERY_ONLY.iter().any(|name| !q.list(name).is_empty())
        || !subtitle_languages(q).is_empty()
        || browse::KIND_FLAGS.iter().any(|(name, _)| q.flag(name) == Some(true))
}

/// The lists of [`query_only`], but for [`subtitle_languages`].
const QUERY_ONLY: &[&str] =
    &["Genres", "GenreIds", "Tags", "OfficialRatings", "AudioLanguages", "PersonIds", "Studios", "StudioIds"];

/// `SubtitleLanguages`, which Jellyfin doesn't read where there are to be
/// no subtitles at all.
pub(crate) fn subtitle_languages(q: &Q) -> Vec<String> {
    if q.flag("HasSubtitles") == Some(false) { Vec::new() } else { q.list("SubtitleLanguages") }
}

/// Works gathered from their shows or named by `Ids`, filtered, sorted and
/// paged here, as [`items`] says.
async fn gathered(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    mut works: Vec<Listed>,
    ids: &[Uuid],
    live: HashMap<Uuid, crate::live_tv::LiveItem>,
) -> JfResult<QueryResult<Listing>> {
    let kinds = kinds_of_media(q);
    let kinds = kinds.as_deref();
    let (excluded, folders) = (excluded(q), of_folders(q));
    works.retain(|w| {
        let kind = w.kind.as_str();
        LISTED_KINDS.contains(&kind)
            && wants(kinds, kind)
            && !excluded.contains(&kind)
            && folders.is_none_or(|folders| is_folder(kind) == folders)
    });
    if query_only(q) {
        // Those named by `Ids` are kept as the catalog's query keeps them;
        // others gathered here (seasons, missing episodes) have none of
        // what it filters on.
        if ids.is_empty() {
            works.clear();
        } else {
            let kept = browse::named_kept(jellyfin, caller, q, ids).await?;
            works.retain(|w| kept.contains(&w.id));
        }
    }
    if let Some(movie) = q.flag("IsMovie") {
        works.retain(|w| (w.kind == "movie") == movie);
    }
    if let Some(series) = q.flag("IsSeries") {
        works.retain(|w| matches!(w.kind.as_str(), "show" | "season" | "episode") == series);
    }
    let sorts = browse::sorts_of(q);
    // A shuffle leaves out what's excluded once it's shuffled and paged.
    let shuffled = live.is_empty() && sorts.iter().any(|(sort, _)| *sort == WorksSort::Random);
    let except: HashSet<Uuid> = q.list("ExcludeItemIds").iter().filter_map(|id| parse(id)).collect();
    if !shuffled {
        works.retain(|w| !except.contains(&w.id));
    }
    let years: Vec<i64> = q.list("Years").iter().filter_map(|y| y.parse().ok()).collect();
    if !q.list("Years").is_empty() {
        works.retain(|w| w.year.is_some_and(|y| years.contains(&y)));
    }
    // Missing episodes are listed only where asked for; those named by
    // `Ids` are, unless `IsMissing` says otherwise.
    let named_only = !q.list("Ids").is_empty() && q.flag("IsMissing").is_none();
    if !named_only {
        let missing = q.flag("IsMissing") == Some(true);
        works.retain(|w| shows::is_virtual(w) == missing);
    }
    let mut near = HashMap::new();
    if let Some(term) = search_term(q) {
        near = browse::nearest(jellyfin, caller, works.iter().map(|w| w.id).collect(), &term).await?;
        works.retain(|w| near.contains_key(&w.id) || w.titles().any(|title| catalog::found_by(title, &term)));
    }
    // By the sort name, as Jellyfin does.
    let bounds = name_bounds(q);
    if bounds != NameBounds::default() {
        works.retain(|w| bounds.keep(&w.sort_name()));
    }
    match browse::having_of(q) {
        Some(having) => browse::keep_having(jellyfin, caller, &having, &mut works).await?,
        None => works.clear(),
    }
    let traits = Traits::of(q);
    traits.keep(jellyfin, caller, &mut works).await?;
    sort_gathered(jellyfin, caller, q, sorts, near, &mut works).await?;
    if !live.is_empty() {
        // With works, those named are all built, then paged: they're few.
        let built = build(jellyfin, caller, works, Fields::of(q)).await?;
        let mut listed: Vec<(Uuid, Listing)> = built
            .into_iter()
            .filter_map(|item| parse(&item.id).map(|id| (id, Listing::work(item))))
            .chain(live.into_iter().map(|(id, item)| (id, Listing::Live(Box::new(item)))))
            .collect();
        // In the order asked, unless a sort is: the works' then, Live TV's
        // after in the order asked.
        let place = |id: &Uuid| ids.iter().position(|i| i == id);
        if q.list("SortBy").is_empty() {
            listed.sort_by_key(|(id, _)| place(id));
            if browse::first_descends(q) {
                listed.reverse();
            }
        } else {
            listed.sort_by_key(|(id, item)| matches!(item, Listing::Live(_)).then(|| place(id)));
        }
        let total = listed.len();
        let start = start_index(q);
        let page = listed.into_iter().skip(start).take(page_limit(q)).map(|(_, item)| item).collect();
        return Ok(QueryResult::new(page, total, start));
    }
    let start = start_index(q);
    // What's excluded is out already, but for a shuffle.
    let (page, total) = browse::page_of(works, &except, start, page_limit(q), |w| w.id);
    let items = build(jellyfin, caller, page, Fields::of(q)).await?.into_iter().map(Listing::work).collect();
    Ok(QueryResult::new(items, total, start))
}

/// `works`, as [`gathered`] has them, by each of `sorts` in turn, as the
/// catalog sorts a library; those alike by name, or a season's and an
/// episode's place. Without a sort, those named by `Ids` stay in the order
/// asked.
async fn sort_gathered(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    mut sorts: Vec<(WorksSort, bool)>,
    mut near: HashMap<Uuid, SortKey>,
    works: &mut [Listed],
) -> JfResult<()> {
    if !q.list("Ids").is_empty() && q.list("SortBy").is_empty() {
        if browse::first_descends(q) {
            works.reverse();
        }
        return Ok(());
    }
    works.sort_by(|a, b| a.sort_key.cmp(&b.sort_key).then(a.id.cmp(&b.id)));
    // None the catalog has: by name.
    if browse::none_asked(&sorts) {
        sorts.push((WorksSort::Name, browse::first_descends(q)));
    }
    if matches!(sorts[..], [(WorksSort::Name, false)]) {
        return Ok(());
    }
    let mut keys = browse::Keys::with_capacity(sorts.len());
    for sort in &sorts {
        if sort.0 == WorksSort::Random {
            // The last: what's alike by those before it stays as shuffled.
            browse::shuffle(works, browse::seed_for(jellyfin, caller, q), |w| w.id);
        } else if sort.0 == WorksSort::Nearest {
            let term = search_term(q).unwrap_or_default();
            for w in works.iter() {
                near.entry(w.id).or_insert_with(|| w.nearest(&term));
            }
            keys.push(std::mem::take(&mut near));
        } else {
            keys.push(keys_of(jellyfin, caller, works, *sort).await?);
        }
    }
    works.sort_by(|a, b| browse::by_keys(&sorts, &keys, a.id, b.id));
    Ok(())
}

/// Where each of `works` is by `sort`: as the catalog has it, or for what
/// it doesn't list (missing episodes, and a season with none here), by what
/// is known of them.
async fn keys_of(
    jellyfin: &Jellyfin,
    caller: &Caller,
    works: &[Listed],
    sort: (WorksSort, bool),
) -> JfResult<HashMap<Uuid, SortKey>> {
    let number = |n: Option<i64>| n.map_or(SortKey::Null, SortKey::Int);
    let each = |key: &dyn Fn(&Listed) -> SortKey| works.iter().map(|w| (w.id, key(w))).collect();
    match sort.0 {
        WorksSort::Name => return Ok(each(&|w| SortKey::Text(w.sort_key.clone()))),
        WorksSort::Place => return Ok(each(&|w| number(w.place()))),
        WorksSort::Year => return Ok(each(&|w| number(w.year))),
        WorksSort::Folders => return Ok(each(&|w| SortKey::Int(is_folder(&w.kind).into()))),
        _ => {}
    }
    let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
    let mut keys = browse::keys_by(jellyfin, caller, &ids, sort).await?;
    if sort.0 == WorksSort::Released {
        // The date it's listed with: a season without its own has its
        // episodes'.
        keys.extend(works.iter().filter_map(|w| Some((w.id, SortKey::Text(w.date()?.to_owned())))));
    }
    let rest: Vec<&Listed> = works.iter().filter(|w| !keys.contains_key(&w.id)).collect();
    if rest.is_empty() {
        return Ok(keys);
    }
    let ids: Vec<Uuid> = rest.iter().map(|w| w.id).collect();
    let catalog = &jellyfin.inner.catalog;
    let watching = matches!(sort.0, WorksSort::TimesWatched | WorksSort::LastPlayed | WorksSort::Watched);
    let data = if watching { catalog.people_data(caller.token.profile, &ids).await? } else { HashMap::new() };
    let rated = sort.0 == WorksSort::AudienceRating;
    let details = if rated { catalog.work_details(&ids).await? } else { HashMap::new() };
    // These are its show's.
    let shows: Vec<Uuid> = rest.iter().filter_map(|w| w.show()).collect();
    let of_show = matches!(sort.0, WorksSort::AgeRating | WorksSort::Studio);
    let shows = if of_show { browse::keys_by(jellyfin, caller, &shows, sort).await? } else { HashMap::new() };
    for work in rest {
        let own = data.get(&work.id);
        let key = match sort.0 {
            WorksSort::Released => work.year.map_or(SortKey::Null, |y| SortKey::Text(y.to_string())),
            WorksSort::Runtime => number(work.episode.as_ref().and_then(|e| e.row.runtime)),
            WorksSort::TimesWatched => SortKey::Int(own.map_or(0, |d| d.times_watched)),
            WorksSort::LastPlayed => number(own.and_then(|d| d.last_watched.max(d.resume.as_ref().map(|r| r.updated)))),
            WorksSort::Watched => SortKey::Int(own.is_some_and(|d| d.watched).into()),
            WorksSort::AudienceRating => {
                details.get(&work.id).and_then(|d| d.audience_rating).map_or(SortKey::Null, SortKey::real)
            }
            WorksSort::Listed => SortKey::Int(0),
            _ => work.show().and_then(|show| shows.get(&show)).cloned().unwrap_or(SortKey::Null),
        };
        keys.insert(work.id, key);
    }
    Ok(keys)
}

/// An item `/Items` lists: a work, a view, or Live TV's channel or program.
#[derive(Serialize, Debug)]
#[serde(untagged)]
pub(crate) enum Listing {
    Work(Box<Item>),
    Live(Box<crate::live_tv::LiveItem>),
}

impl Listing {
    pub(crate) fn work(item: Item) -> Self {
        Self::Work(Box::new(item))
    }

    pub(crate) fn hex_id(&self) -> &str {
        match self {
            Self::Work(item) => item.hex_id(),
            Self::Live(item) => item.hex_id(),
        }
    }
}

/// What `Filters` (`IsResumable`, `IsPlayed`, `IsUnplayed`, `IsFavorite`,
/// `Likes`, `Dislikes`, `IsFavoriteOrLikes`), `IsPlayed`, `IsResumable` and `IsFavorite` keep, by the
/// profile's watch state.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Traits {
    pub(crate) played: Option<bool>,
    pub(crate) resumable: bool,
    /// In My List, or not.
    pub(crate) favorite: Option<bool>,
    /// Rated as a like.
    pub(crate) likes: bool,
    /// Rated, but not as a like.
    pub(crate) dislikes: bool,
    /// In My List or rated as a like.
    pub(crate) favorite_or_likes: bool,
}

impl Traits {
    pub(crate) fn of(q: &Q) -> Self {
        let filters: Vec<String> = q.list("Filters").iter().map(|f| f.to_ascii_lowercase()).collect();
        let has = |name: &str| filters.iter().any(|f| f == name);
        let played = q.flag("IsPlayed").or_else(|| {
            if has("isplayed") {
                Some(true)
            } else if has("isunplayed") {
                Some(false)
            } else {
                None
            }
        });
        Self {
            played,
            resumable: has("isresumable") || q.flag("IsResumable") == Some(true),
            favorite: if has("isfavorite") { Some(true) } else { q.flag("IsFavorite") },
            likes: has("likes"),
            dislikes: has("dislikes"),
            favorite_or_likes: has("isfavoriteorlikes"),
        }
    }

    /// Whether they keep only what's in My List or rated, as only titles
    /// are.
    pub(crate) fn by_my_list_or_rating(self) -> bool {
        self.favorite == Some(true) || self.likes || self.dislikes || self.favorite_or_likes
    }

    /// Whether they keep anything out.
    pub(crate) fn any(self) -> bool {
        self.played.is_some()
            || self.resumable
            || self.favorite.is_some()
            || self.likes
            || self.dislikes
            || self.favorite_or_likes
    }

    /// Keeps the works they keep.
    pub(crate) async fn keep(self, jellyfin: &Jellyfin, caller: &Caller, works: &mut Vec<Listed>) -> JfResult<()> {
        if !self.any() {
            return Ok(());
        }
        let catalog = &jellyfin.inner.catalog;
        let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
        let data = catalog.people_data(caller.token.profile, &ids).await?;
        let listed = |w: &Listed| data.get(&w.id).is_some_and(|d| d.listed.is_some());
        let rating = |w: &Listed| data.get(&w.id).and_then(|d| d.rating);
        let liked = |w: &Listed| rating(w).is_some_and(|r| r >= LIKED_FROM);
        if let Some(favorite) = self.favorite {
            works.retain(|w| listed(w) == favorite);
        }
        if self.likes {
            works.retain(|w| liked(w));
        }
        if self.dislikes {
            works.retain(|w| rating(w).is_some_and(|r| r < LIKED_FROM));
        }
        if self.favorite_or_likes {
            works.retain(|w| listed(w) || liked(w));
        }
        if self.resumable {
            // As Continue Watching has it: not a work taken off it.
            works.retain(|w| data.get(&w.id).is_some_and(|d| d.resume.is_some() && !d.hidden));
        }
        if let Some(played) = self.played {
            let counts = show_counts_of(jellyfin, caller, works).await?;
            works.retain(|w| is_played(w, &data, &counts) == played);
        }
        Ok(())
    }
}

/// The counts of the shows among `works`, as the caller's profile sees
/// their episodes, for [`is_played`].
async fn show_counts_of(jellyfin: &Jellyfin, caller: &Caller, works: &[Listed]) -> JfResult<HashMap<Uuid, ShowCounts>> {
    let shows: Vec<Uuid> = works.iter().filter(|w| w.kind == "show").map(|w| w.id).collect();
    if shows.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(jellyfin.inner.catalog.show_counts(&caller.limits.access, caller.token.profile, &shows).await?)
}

/// Whether the profile has watched a work: a show or a season, every
/// episode of it here.
fn is_played(work: &Listed, data: &HashMap<Uuid, PeopleData>, counts: &HashMap<Uuid, ShowCounts>) -> bool {
    match work.kind.as_str() {
        "show" => counts.get(&work.id).is_some_and(|c| c.here > 0 && c.watched >= c.here),
        "season" => work.season.as_ref().is_some_and(|s| s.here > 0 && s.watched >= s.here),
        _ => data.get(&work.id).is_some_and(|d| d.watched),
    }
}

/// The most items a page asks for, up to [`LIMIT_AT_MOST`].
pub(crate) fn page_limit(q: &Q) -> usize {
    q.number("Limit").and_then(|n| usize::try_from(n).ok()).unwrap_or(LIMIT_AT_MOST).min(LIMIT_AT_MOST)
}

/// The `StartIndex` asked for, which answers give back as asked, past the
/// end too.
pub(crate) fn start_index(q: &Q) -> usize {
    usize::try_from(q.number("StartIndex").unwrap_or(0)).unwrap_or(0)
}

/// What the catalog's queries page by: the `StartIndex` and the `Limit`
/// asked for, or `unsaid` without a `Limit`.
pub(crate) fn offset_and_limit(q: &Q, unsaid: usize) -> (u32, u32) {
    let limit = if q.number("Limit").is_some() { page_limit(q) } else { unsaid };
    (u32::try_from(start_index(q)).unwrap_or(u32::MAX), u32::try_from(limit).unwrap_or(u32::MAX))
}

/// The page of `items` that `StartIndex` and `Limit` ask for.
pub(crate) fn paged<T>(items: Vec<T>, q: &Q) -> QueryResult<T> {
    let total = items.len();
    let start = start_index(q);
    QueryResult::new(items.into_iter().skip(start).take(page_limit(q)).collect(), total, start)
}

async fn user_items(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Response> {
    check_user(&caller, &user)?;
    items(State(jellyfin), caller, q).await
}

/// `/Items/{id}`: a movie or an episode with its media sources (by one of
/// theirs, as that version), a show, a season, a view, a person, Live TV's
/// channel, program or view, or a genre or studio.
async fn item(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>, q: Q) -> JfResult<Response> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let Named { id, copy } = jellyfin.item_named(caller.token.id, &id).ok_or(JfError::NotFound)?;
    if let Some(library) = libraries(&jellyfin, &caller).await?.iter().find(|l| l.id == id) {
        return Ok(Json(view(&jellyfin, library)).into_response());
    }
    if let Some(work) = named(&jellyfin, &caller, &[id]).await?.pop() {
        let work = Listed { version: copy, ..work };
        let item =
            build(&jellyfin, &caller, vec![work], Fields::all()).await?.into_iter().next().ok_or(JfError::NotFound)?;
        if item.media_sources.is_some() {
            crate::trickplay::opened(&jellyfin, &caller, id);
        }
        return Ok(Json(item).into_response());
    }
    if let Some(person) = browse::person(&jellyfin, &caller, id).await? {
        return Ok(Json(person).into_response());
    }
    if let Some(folder) = crate::lists::item(&jellyfin, &caller, id).await? {
        return Ok(Json(folder).into_response());
    }
    if id == crate::live_tv::view_id(&jellyfin) && crate::live_tv::has_live(&jellyfin, &caller).await? {
        return Ok(Json(live_view(&jellyfin).await).into_response());
    }
    // Live TV's trouble doesn't keep a genre or a studio from opening.
    let live = crate::live_tv::item(&jellyfin, &caller, id).await;
    if let Ok(Some(live)) = live {
        return Ok(live);
    }
    if let Some(named) = browse::genre_or_studio(&jellyfin, &caller, id).await? {
        return Ok(Json(named).into_response());
    }
    live?.ok_or(JfError::NotFound)
}

/// `/Items/{id}/Ancestors`: what a work is in, the nearest first: an
/// episode's season and show, a season's show, then the first library in
/// the profile's order that holds it, else that holds its show. Anything
/// else is in nothing here.
async fn ancestors(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<Vec<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let id = jellyfin.item_named(caller.token.id, &id).ok_or(JfError::NotFound)?.id;
    let (parent, show) = jellyfin.inner.catalog.parents(&[id]).await?.remove(&id).unwrap_or((id, id));
    // Itself first, for whether it's seen; a parent that's the show, once.
    let mut above = named(&jellyfin, &caller, &[id, parent, show]).await?;
    if above.first().is_none_or(|work| work.id != id) {
        return Ok(Json(Vec::new()));
    }
    above.remove(0);
    let mut items = build(&jellyfin, &caller, above, Fields::of(&q)).await?;
    let libraries = libraries_in_order(&jellyfin, caller.token.profile, &caller.limits.access).await?;
    // An episode with nothing here is in no library of its own.
    for work in [id, show] {
        let holding = jellyfin.inner.catalog.libraries_holding(&[work]).await?.libraries;
        if let Some(library) = libraries.iter().find(|l| holding.contains(&l.library.id)) {
            items.push(view(&jellyfin, &library.library));
            break;
        }
    }
    Ok(Json(items))
}

/// `DELETE /Items/{id}`: only a finished recording the caller sees, which
/// goes as `DELETE /LiveTv/Recordings/{id}` takes it. Nothing else is
/// deleted through this API.
async fn delete_item(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>) -> JfResult<StatusCode> {
    let id = parse(&id).ok_or(JfError::NotFound)?;
    if crate::recordings::delete_recorded(&jellyfin, &caller, id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(JfError::Forbidden)
    }
}

async fn user_item(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
    q: Q,
) -> JfResult<Response> {
    check_user(&caller, &user)?;
    item(State(jellyfin), caller, Path(id), q).await
}

/// `/UserItems/Resume`: Continue Watching's movies and episodes, the
/// latest first; with `ParentId`, a library's, a show's or a season's. All
/// are `Video`: none for `MediaTypes` of `Audio` or `Book` alone, which an
/// app's Continue Listening and Continue Reading ask for.
async fn resume(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    let parent = q.get("ParentId").map(|parent| parse(parent).ok_or(JfError::NotFound)).transpose()?;
    let mut kinds = listed_kinds(&q, &["movie", "episode"]);
    kinds.retain(|kind| matches!(*kind, "movie" | "episode"));
    let start = start_index(&q);
    // An app's Home asks for each kind of media: nothing's read for those
    // there are none of.
    if kinds.is_empty() {
        return Ok(Json(QueryResult::new(Vec::new(), 0, start)));
    }
    let (offset, limit) = offset_and_limit(&q, RESUME);
    let (ids, total) = catalog.resumable(access, caller.token.profile, &kinds, parent, offset, limit).await?;
    let mut summaries = catalog.work_summaries(access, &ids).await?;
    let page = ids.iter().filter_map(|id| summaries.remove(id)).map(|w| Listed::of(w, None)).collect();
    let total = usize::try_from(total).unwrap_or(0);
    let items = build(&jellyfin, &caller, page, Fields::of(&q)).await?;
    Ok(Json(QueryResult::new(items, total, start)))
}

async fn user_resume(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    check_user(&caller, &user)?;
    resume(State(jellyfin), caller, q).await
}

/// `/Items/Latest`: what arrived last in a library (`ParentId`) or every
/// one, the latest first. A movie library's movies; a show library's
/// episodes, grouped by show as Jellyfin groups them (`GroupItems`, on
/// unless it's `false`): a show with several new episodes is listed once,
/// as its show, with how many as its `ChildCount`; one with a single new
/// episode, as that episode. With `IsPlayed`, only those played or not.
async fn latest(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<Vec<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let kinds = kinds(&q);
    let kinds = kinds.as_deref();
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    let limit = q.number("Limit").and_then(|n| usize::try_from(n).ok()).unwrap_or(LATEST).min(LATEST_AT_MOST);
    let group = q.flag("GroupItems") != Some(false);
    let played = q.flag("IsPlayed");
    let mut libraries = libraries(&jellyfin, &caller).await?;
    if let Some(parent) = q.get("ParentId") {
        let parent = parse(parent).ok_or(JfError::NotFound)?;
        libraries.retain(|l| l.id == parent);
    }
    let mut found: Vec<(i64, Listed)> = Vec::new();
    // By show, across libraries.
    let mut groups: Vec<LatestGroup> = Vec::new();
    for library in &libraries {
        if library.kind == "movies" {
            if !wants(kinds, "movie") {
                continue;
            }
            let movies =
                catalog.recently_added(access, library.id, u32::try_from(LATEST_AT_MOST).unwrap_or(100)).await?;
            let ids: Vec<Uuid> = movies.iter().map(|m| m.id).collect();
            let arrivals = catalog.arrivals(access, &ids, Some(library.id)).await?;
            let data = catalog.people_data(caller.token.profile, &ids).await?;
            for movie in movies.into_iter().filter(|m| m.kind == "movie") {
                if played.is_some_and(|p| data.get(&movie.id).is_some_and(|d| d.watched) != p) {
                    continue;
                }
                found.push((arrivals.get(&movie.id).copied().unwrap_or(0), Listed::of(movie, Some(library.id))));
            }
            continue;
        }
        if !wants(kinds, "episode") && !wants(kinds, "show") {
            continue;
        }
        let rows = catalog.episodes(access, EpisodesOf::Library(library.id), true, Some(LATEST_EPISODES_READ)).await?;
        let episodes = shows::fold(rows);
        let ids: Vec<Uuid> = episodes.iter().map(|e| e.row.id).collect();
        let data = catalog.people_data(caller.token.profile, &ids).await?;
        for episode in episodes {
            if played.is_some_and(|p| data.get(&episode.row.id).is_some_and(|d| d.watched) != p) {
                continue;
            }
            if !group {
                found.push((episode.row.added.unwrap_or(0), shows::episode_listed(&episode)));
                continue;
            }
            // A show across libraries is one group: its new episodes in
            // each, an episode in two once.
            let at = episode.row.added.unwrap_or(0);
            match groups.iter_mut().find(|g| g.show == episode.row.show) {
                Some(g) => {
                    if at > g.at {
                        g.at = at;
                        g.library = library.id;
                    }
                    if !g.episodes.iter().any(|e| e.row.id == episode.row.id) {
                        g.episodes.push(episode);
                    }
                }
                None => groups.push(LatestGroup {
                    show: episode.row.show,
                    library: library.id,
                    at,
                    episodes: vec![episode],
                }),
            }
        }
    }
    let shows: Vec<Uuid> = groups.iter().filter(|g| g.episodes.len() > 1).map(|g| g.show).collect();
    let mut summaries = catalog.work_summaries(access, &shows).await?;
    for g in groups {
        if g.episodes.len() > 1 {
            if let Some(summary) = summaries.remove(&g.show) {
                let mut listed = Listed::of(summary, Some(g.library));
                listed.count = Some(i64::try_from(g.episodes.len()).unwrap_or(i64::MAX));
                found.push((g.at, listed));
            }
        } else if let Some(episode) = g.episodes.first() {
            found.push((g.at, shows::episode_listed(episode)));
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    // A work in two libraries, once, where it arrived last; grouped, a
    // show once, whether as itself or an episode.
    let mut seen = HashSet::new();
    let page: Vec<Listed> = found
        .into_iter()
        .map(|(_, listed)| listed)
        .filter(|l| seen.insert(if group { l.show().unwrap_or(l.id) } else { l.id }))
        .take(limit)
        .collect();
    Ok(Json(build(&jellyfin, &caller, page, Fields::of(&q)).await?))
}

/// A show's new episodes in Latest: when the newest arrived, and in
/// which library.
struct LatestGroup {
    show: Uuid,
    library: Uuid,
    at: i64,
    episodes: Vec<Episode>,
}

async fn user_latest(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Json<Vec<Item>>> {
    check_user(&caller, &user)?;
    latest(State(jellyfin), caller, q).await
}

async fn empty_array(_caller: Caller) -> Json<[(); 0]> {
    Json([])
}

/// `works` with each season's and episode's place in its show, read
/// where its listing didn't give it; those whose show the caller doesn't
/// see are left out.
async fn places(jellyfin: &Jellyfin, caller: &Caller, works: Vec<Listed>) -> JfResult<Vec<Listed>> {
    let lacks = |w: &Listed| (w.kind == "season" && w.season.is_none()) || (w.kind == "episode" && w.episode.is_none());
    let lacking: Vec<Uuid> = works.iter().filter(|w| lacks(w)).map(|w| w.id).collect();
    if lacking.is_empty() {
        return Ok(works);
    }
    let parents = jellyfin.inner.catalog.parents(&lacking).await?;
    let mut trees: HashMap<Uuid, Option<Tree>> = HashMap::new();
    let mut placed = Vec::with_capacity(works.len());
    for work in works {
        if !lacks(&work) {
            placed.push(work);
            continue;
        }
        let Some((_, show)) = parents.get(&work.id) else { continue };
        if !trees.contains_key(show) {
            let tree = shows::tree(jellyfin, caller, *show).await?;
            trees.insert(*show, tree);
        }
        let Some(Some(tree)) = trees.get(show) else { continue };
        let found = if work.kind == "season" { tree.season_listed(work.id) } else { tree.episode_listed(work.id) };
        if let Some(mut found) = found {
            found.library = work.library;
            found.count = work.count;
            placed.push(found);
        }
    }
    Ok(placed)
}

/// A `YYYY-MM-DD` date as Jellyfin writes dates; none for less than a
/// day.
fn premiere(date: Option<&str>) -> Option<String> {
    let day = date?.get(..10)?;
    (day.len() == 10 && day.as_bytes().get(4) == Some(&b'-')).then(|| format!("{day}T00:00:00.0000000Z"))
}

/// The pictures of a work and of the show it's of, by kind, as tags.
struct Pictures {
    posters: HashMap<Uuid, catalog::Picture>,
    backdrops: HashMap<Uuid, catalog::Picture>,
    logos: HashMap<Uuid, catalog::Picture>,
    thumbs: HashMap<Uuid, catalog::Picture>,
}

impl Pictures {
    async fn of(jellyfin: &Jellyfin, works: &[Uuid]) -> JfResult<Self> {
        let [posters, backdrops, logos, thumbs] =
            jellyfin.inner.catalog.chosen_pictures_of(works, ["poster", "backdrop", "logo", "thumb"]).await?;
        Ok(Self { posters, backdrops, logos, thumbs })
    }

    fn tag(map: &HashMap<Uuid, catalog::Picture>, work: Uuid) -> Option<String> {
        map.get(&work).map(|p| tag(&p.hash))
    }

    fn poster(&self, work: Uuid) -> Option<String> {
        Self::tag(&self.posters, work)
    }

    fn backdrop(&self, work: Uuid) -> Option<String> {
        Self::tag(&self.backdrops, work)
    }

    fn logo(&self, work: Uuid) -> Option<String> {
        Self::tag(&self.logos, work)
    }

    fn thumb(&self, work: Uuid) -> Option<String> {
        Self::tag(&self.thumbs, work)
    }

    /// A season's or an episode's show's pictures, as Jellyfin gives them
    /// on its item.
    fn of_show(&self, item: &mut Item, show: Uuid) {
        let id = hex(show);
        item.series_primary_image_tag = self.poster(show);
        if let Some(backdrop) = self.backdrop(show) {
            item.parent_backdrop_item_id = Some(id.clone());
            item.parent_backdrop_image_tags = Some(vec![backdrop]);
        }
        if let Some(logo) = self.logo(show) {
            item.parent_logo_item_id = Some(id.clone());
            item.parent_logo_image_tag = Some(logo);
        }
        if let Some(thumb) = self.thumb(show) {
            item.parent_thumb_item_id = Some(id);
            item.parent_thumb_image_tag = Some(thumb);
        }
    }
}

/// The aspect ratio of a picture whose size is known.
fn aspect(picture: Option<&catalog::Picture>) -> Option<f64> {
    picture.and_then(|p| match (p.width, p.height) {
        (Some(w), Some(h)) if h > 0 => Some(w as f64 / h as f64),
        _ => None,
    })
}

/// Items for `works`, as apps read them: movies, shows, seasons and
/// episodes, with their watch state and pictures, a season's and an
/// episode's show's pictures, their age rating and audience rating, and
/// what `fields` asks for: genres, studios, people, taglines, and a movie's
/// or an episode's media sources, which are made for the caller's sign-in.
pub(crate) async fn build(
    jellyfin: &Jellyfin,
    caller: &Caller,
    works: Vec<Listed>,
    fields: Fields,
) -> JfResult<Vec<Item>> {
    let with_sources = fields.sources || fields.trickplay;
    let mut tracks = None;
    let works = places(jellyfin, caller, works).await?;
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
    let mut with_shows = ids.clone();
    for show in works.iter().filter_map(Listed::show) {
        if !with_shows.contains(&show) {
            with_shows.push(show);
        }
    }
    let facts = catalog.work_facts(&ids).await?;
    let details = catalog.work_details(&ids).await?;
    let pictures = Pictures::of(jellyfin, &with_shows).await?;
    let data = catalog.people_data(caller.token.profile, &ids).await?;
    let durations = catalog.durations(access, &ids).await?;
    let arrivals = catalog.arrivals(access, &ids, None).await?;
    let deletable = crate::recordings::deletable(jellyfin, caller, &ids).await?;
    let shows: Vec<Uuid> = works.iter().filter(|w| w.kind == "show").map(|w| w.id).collect();
    let counts = if shows.is_empty() {
        HashMap::new()
    } else {
        catalog.show_counts(access, caller.token.profile, &shows).await?
    };
    let mut items = Vec::with_capacity(works.len());
    for work in works {
        let id = hex(work.id);
        let facts = facts.get(&work.id);
        let mut item = Item {
            name: work.title.clone(),
            server_id: jellyfin.server_id(),
            id: id.clone(),
            media_type: media_of(&work.kind),
            date_created: arrivals.get(&work.id).copied().map(iso),
            sort_name: Some(work.sort_title.clone()),
            production_year: work.year,
            overview: facts.and_then(|f| f.summary.clone()),
            provider_ids: facts.map(|f| provider_ids(&f.ids)),
            parent_id: work.library.map(hex),
            play_access: Some("Full"),
            location_type: Some("FileSystem"),
            // A finished recording the caller sees: deleting it deletes
            // the recording.
            can_delete: deletable.contains(&work.id),
            official_rating: facts.and_then(|f| f.content_rating.clone()),
            community_rating: details.get(&work.id).and_then(|d| d.audience_rating),
            ..Item::default()
        };
        let detail = details.get(&work.id);
        if fields.genres {
            let genres = facts.map(|f| f.genres.clone()).unwrap_or_default();
            item.genre_items = Some(genres.iter().map(|g| NameId::new(jellyfin, "genre", g)).collect());
            item.genres = Some(genres);
        }
        if fields.studios {
            let studios = detail.map(|d| d.studios.as_slice()).unwrap_or_default();
            item.studios = Some(studios.iter().map(|s| NameId::new(jellyfin, "studio", s)).collect());
        }
        if fields.taglines {
            item.taglines = Some(detail.and_then(|d| d.tagline.clone()).into_iter().collect());
        }
        if fields.people {
            item.people = Some(people(jellyfin, work.id).await?);
        }
        match work.kind.as_str() {
            "show" => {
                let counts = counts.get(&work.id).copied().unwrap_or_default();
                item.kind = "Series";
                item.is_folder = true;
                item.original_title = facts.and_then(|f| f.original_title.clone()).filter(|t| *t != work.title);
                item.premiere_date = premiere(facts.and_then(|f| f.date.as_deref()));
                item.status = match catalog.show_facts(work.id).await?.and_then(|f| f.status).as_deref() {
                    Some("continuing") => Some("Continuing"),
                    Some("ended" | "canceled") => Some("Ended"),
                    _ => None,
                };
                // A show standing for its newest episodes counts them, as
                // Jellyfin's Latest does.
                item.child_count = Some(work.count.unwrap_or(counts.seasons));
                item.user_data = Some(folder_data(&id, counts.here, counts.watched).with_own(data.get(&work.id)));
                insert(&mut item.image_tags, "Primary", pictures.poster(work.id));
                insert(&mut item.image_tags, "Logo", pictures.logo(work.id));
                insert(&mut item.image_tags, "Thumb", pictures.thumb(work.id));
                item.backdrop_image_tags = pictures.backdrop(work.id).into_iter().collect();
                item.primary_image_aspect_ratio = aspect(pictures.posters.get(&work.id));
            }
            "season" => {
                let Some(season) = &work.season else { continue };
                item.kind = "Season";
                item.is_folder = true;
                item.index_number = Some(season.number);
                item.parent_id = Some(hex(season.show));
                item.series_id = Some(hex(season.show));
                item.series_name = Some(season.show_title.clone());
                item.overview = season.summary.clone().or(item.overview);
                item.premiere_date = premiere(season.date.as_deref());
                item.child_count = Some(season.here);
                item.user_data = Some(folder_data(&id, season.here, season.watched).with_own(data.get(&work.id)));
                if season.here == 0 {
                    item.location_type = Some("Virtual");
                }
                insert(&mut item.image_tags, "Primary", pictures.poster(work.id));
                insert(&mut item.image_tags, "Thumb", pictures.thumb(work.id));
                item.backdrop_image_tags = pictures.backdrop(work.id).into_iter().collect();
                item.primary_image_aspect_ratio = aspect(pictures.posters.get(&work.id));
                pictures.of_show(&mut item, season.show);
            }
            "episode" => {
                let Some(episode) = &work.episode else { continue };
                let row = &episode.row;
                let duration = durations.get(&work.id).copied().or(row.duration);
                item.kind = "Episode";
                item.can_download = caller.downloads() && episode.here();
                item.index_number = row.number;
                item.index_number_end = episode.end;
                item.parent_index_number = Some(row.season_number);
                item.parent_id = Some(hex(row.season));
                item.series_id = Some(hex(row.show));
                item.series_name = Some(row.show_title.clone());
                item.season_id = Some(hex(row.season));
                item.season_name = Some(row.season_title.clone());
                item.premiere_date = premiere(row.date.as_deref());
                item.run_time_ticks = duration.or(row.runtime).map(|d| d * TICKS_PER_MS);
                item.user_data = Some(user_data(&id, data.get(&work.id), duration));
                if episode.here() {
                    item.video_type = Some("VideoFile");
                } else {
                    item.location_type = Some("Virtual");
                }
                // An episode's still is its primary picture.
                insert(&mut item.image_tags, "Primary", pictures.thumb(work.id));
                item.primary_image_aspect_ratio = aspect(pictures.thumbs.get(&work.id));
                item.series_thumb_image_tag = pictures.thumb(row.show);
                pictures.of_show(&mut item, row.show);
                if (with_sources || work.version.is_some()) && episode.here() {
                    sources(jellyfin, caller, &work, fields, &mut tracks, &ids, &mut item).await?;
                }
            }
            _ => {
                let duration = durations.get(&work.id).copied();
                item.kind = "Movie";
                item.can_download = caller.downloads();
                item.original_title = facts.and_then(|f| f.original_title.clone()).filter(|t| *t != work.title);
                item.premiere_date = premiere(facts.and_then(|f| f.date.as_deref()));
                item.run_time_ticks = duration.map(|d| d * TICKS_PER_MS);
                item.video_type = Some("VideoFile");
                item.user_data = Some(user_data(&id, data.get(&work.id), duration));
                insert(&mut item.image_tags, "Primary", pictures.poster(work.id));
                item.backdrop_image_tags = pictures.backdrop(work.id).into_iter().collect();
                item.primary_image_aspect_ratio = aspect(pictures.posters.get(&work.id));
                if with_sources || work.version.is_some() {
                    sources(jellyfin, caller, &work, fields, &mut tracks, &ids, &mut item).await?;
                }
            }
        }
        items.push(item);
    }
    Ok(items)
}

/// A work's credits as Jellyfin's people: cast in order, then crew.
async fn people(jellyfin: &Jellyfin, work: Uuid) -> JfResult<Vec<Person>> {
    let credits = jellyfin.inner.catalog.credits(work).await?;
    Ok(credits
        .into_iter()
        .map(|c| {
            let (kind, crew) = person_kind(&c.role);
            let role =
                if c.role == "cast" { Some(c.character).filter(|r| !r.is_empty()) } else { crew.map(str::to_owned) };
            Person { name: c.name, id: hex(c.person), role, kind, primary_image_tag: c.photo.map(|p| tag(&p.hash)) }
        })
        .collect())
}

/// A person as an item: their photo, biography, birth, death and
/// birthplace, where known.
pub(crate) fn person_item(jellyfin: &Jellyfin, person: &PersonDetail) -> Item {
    let mut item = Item {
        name: person.name.clone(),
        server_id: jellyfin.server_id(),
        id: hex(person.id),
        sort_name: Some(person.name.to_lowercase()),
        overview: person.biography.clone(),
        premiere_date: premiere(person.born.as_deref()),
        end_date: premiere(person.died.as_deref()),
        production_locations: person.birthplace.clone().map(|b| vec![b]),
        kind: "Person",
        media_type: "Unknown",
        location_type: Some("FileSystem"),
        ..Item::default()
    };
    insert(&mut item.image_tags, "Primary", person.photo.as_ref().map(|p| tag(&p.hash)));
    item.primary_image_aspect_ratio = aspect(person.photo.as_ref());
    item
}

/// A genre or a studio (`kind`) as an item: its name and id.
pub(crate) fn name_item(jellyfin: &Jellyfin, kind: &str, name: &str) -> Item {
    Item {
        name: name.to_owned(),
        server_id: jellyfin.server_id(),
        id: jellyfin.name_id(kind, name),
        sort_name: Some(catalog::alike(name)),
        kind: if kind == "genre" { "Genre" } else { "Studio" },
        media_type: "Unknown",
        location_type: Some("FileSystem"),
        ..Item::default()
    }
}

fn insert(tags: &mut BTreeMap<&'static str, String>, kind: &'static str, tag: Option<String>) {
    if let Some(tag) = tag {
        tags.insert(kind, tag);
    }
}

/// The profile's audio and subtitle settings, and the subtitles it chose
/// for a listing's works: read once for the listing, when an item first
/// needs them.
struct ListingTracks {
    settings: catalog::TracksWanted,
    chosen: HashMap<Uuid, catalog::SubtitleChoice>,
}

/// A movie's or an episode's copies as its media sources, the first's
/// file and tracks as the item's, as `fields` asks; and their seek
/// previews, by media source id. The version it was asked for as is first,
/// its length the item's. `tracks` are the listing's, read on
/// first need for all its `works`.
#[allow(clippy::too_many_arguments, reason = "a listing's state, passed down")]
async fn sources(
    jellyfin: &Jellyfin,
    caller: &Caller,
    listed: &Listed,
    fields: Fields,
    tracks: &mut Option<ListingTracks>,
    works: &[Uuid],
    item: &mut Item,
) -> JfResult<()> {
    let work = listed.id;
    let Some(mut full) = jellyfin.inner.catalog.work_to_play(&caller.limits.access, work).await? else {
        return Ok(());
    };
    if let Some(at) = listed.version.and_then(|version| full.copies.iter().position(|c| c.id == version)) {
        full.copies[..=at].rotate_right(1);
        if let Some(duration) = full.copies[0].duration {
            item.run_time_ticks = Some(duration * TICKS_PER_MS);
        }
    }
    if fields.trickplay {
        item.trickplay = trickplay(jellyfin, caller, &full.copies).await?;
    }
    if !fields.sources {
        return Ok(());
    }
    let catalog = &jellyfin.inner.catalog;
    let tracks = match tracks {
        Some(tracks) => tracks,
        None => {
            let profile = caller.token.profile;
            let chosen = playback::subtitles::chosen_of(catalog, profile, works).await;
            tracks.insert(ListingTracks { settings: catalog.tracks_wanted(profile).await, chosen })
        }
    };
    let audio = tracks.settings.audio.languages(full.original_language.as_deref());
    let subtitles =
        playback::subtitles::Wanted::kept(tracks.chosen.get(&work).cloned(), tracks.settings.subtitles.clone());
    let sources: Vec<MediaSource> =
        full.copies.iter().map(|copy| media_source(jellyfin, caller, &full, copy, &audio, &subtitles)).collect();
    if let Some(first) = sources.first() {
        item.path = Some(first.path.clone());
        item.container = first.container.clone();
        item.media_streams = Some(first.media_streams.clone());
    }
    item.media_sources = Some(sources);
    Ok(())
}

/// The seek previews of `copies`, as `Trickplay` gives them: by media
/// source id, then by width (the one the server makes). Copies of one file
/// with previews made; `None` when none has, as apps take that as nothing
/// to show (jellyfin.md#trickplay).
pub(crate) async fn trickplay(
    jellyfin: &Jellyfin,
    caller: &Caller,
    copies: &[CopyToPlay],
) -> JfResult<Option<BTreeMap<String, BTreeMap<String, TrickplayInfo>>>> {
    let files: Vec<Uuid> =
        copies.iter().filter_map(|c| if let [part] = c.parts.as_slice() { Some(part.file) } else { None }).collect();
    let made = jellyfin.inner.catalog.previews_of_files(&files).await?;
    let mut by_source = BTreeMap::new();
    for copy in copies {
        let [part] = copy.parts.as_slice() else { continue };
        let Some(set) = made.get(&part.file) else { continue };
        let id = jellyfin.inner.keys.media_source(caller.token.id, copy.id);
        let mut widths = BTreeMap::new();
        widths.insert(set.width.to_string(), TrickplayInfo::of(set));
        by_source.insert(id, widths);
    }
    Ok((!by_source.is_empty()).then_some(by_source))
}

/// A show's or season's watch state as apps read it: played once every
/// episode here is, and how many are left.
pub(crate) fn folder_data(id: &str, here: i64, watched: i64) -> UserData {
    let watched = watched.clamp(0, here.max(0));
    UserData {
        playback_position_ticks: 0,
        play_count: 0,
        is_favorite: false,
        played: here > 0 && watched >= here,
        key: id.to_owned(),
        item_id: id.to_owned(),
        last_played_date: None,
        played_percentage: (here > 0 && watched > 0).then(|| watched as f64 / here as f64 * 100.0),
        unplayed_item_count: Some(here.max(0) - watched),
        rating: None,
        likes: None,
    }
}

/// A picture's tag: what changes when the picture does.
pub(crate) fn tag(hash: &str) -> String {
    hash.chars().take(32).collect()
}

/// Provider ids as Jellyfin names them.
fn provider_ids(ids: &[(String, String)]) -> BTreeMap<&'static str, String> {
    ids.iter()
        .filter_map(|(provider, value)| {
            let name = match provider.as_str() {
                "tmdb" => "Tmdb",
                "imdb" => "Imdb",
                "tvdb" => "Tvdb",
                _ => return None,
            };
            Some((name, value.clone()))
        })
        .collect()
}

/// The watch state as apps read it: played, and the resume point where
/// there's one (a work played again has both).
pub(crate) fn user_data(id: &str, data: Option<&PeopleData>, duration: Option<i64>) -> UserData {
    let watched = data.is_some_and(|d| d.watched);
    let resume = data.and_then(|d| d.resume);
    let position = resume.map(|r| r.position).unwrap_or(0);
    let length = resume.and_then(|r| r.duration).or(duration).filter(|d| *d > 0);
    UserData {
        playback_position_ticks: position * TICKS_PER_MS,
        play_count: data.map(|d| d.times_watched).unwrap_or(0),
        is_favorite: false,
        played: watched,
        key: id.to_owned(),
        item_id: id.to_owned(),
        last_played_date: data.and_then(|d| d.last_watched.or(resume.map(|r| r.updated))).map(iso),
        played_percentage: length
            .filter(|_| position > 0)
            .map(|d| (position as f64 / d as f64 * 100.0).clamp(0.0, 100.0)),
        unplayed_item_count: None,
        rating: None,
        likes: None,
    }
    .with_own(data)
}

/// Jellyfin's container names.
fn container_name(container: &str) -> String {
    match container {
        c if c.starts_with("matroska") => "mkv".into(),
        c if c.starts_with("mov,mp4") || c == "mov" => "mp4".into(),
        "mpegts" => "ts".into(),
        c => c.split(',').next().unwrap_or(c).to_owned(),
    }
}

/// A copy as a media source, its id made for the caller's sign-in. Played
/// as it is unless `PlaybackInfo` decides otherwise; a copy of several
/// parts never is, as an app plays one file: its stream joins them
/// (jellyfin.md#playing). Its path is the first file's name alone, never
/// where it is. Its tracks are `work`'s original where the file marks none
/// and they're in its original language (playback.md#audio).
pub(crate) fn media_source(
    jellyfin: &Jellyfin,
    caller: &Caller,
    work: &catalog::WorkToPlay,
    copy: &CopyToPlay,
    audio_languages: &[String],
    subtitles: &playback::subtitles::Wanted,
) -> MediaSource {
    let id = jellyfin.inner.keys.media_source(caller.token.id, copy.id);
    jellyfin.plays().source_given(&id, caller.token.id, work.id, copy.id);
    let part = copy.parts.first();
    // The subtitle files beside it are tracks too, numbered as playback
    // numbers them.
    let info: Option<MediaInfo> = part.and_then(|p| playback::offered::media(p, work.original_language.as_deref()));
    let streams = info.as_ref().map(|i| i.streams.iter().map(stream).collect()).unwrap_or_default();
    let (audio, subtitle) =
        info.as_ref().map(|i| playback::offered::defaults(i, subtitles, audio_languages)).unwrap_or_default();
    let file_name = part.and_then(|p| p.path.rsplit('/').next()).unwrap_or(&work.title).to_owned();
    let stem = file_name.rsplit_once('.').map_or(file_name.as_str(), |(stem, _)| stem).to_owned();
    let one_file = copy.parts.len() <= 1;
    MediaSource {
        protocol: "File",
        id,
        path: format!("/{file_name}"),
        kind: "Default",
        container: part.and_then(|p| p.container.as_deref()).map(container_name),
        size: copy.parts.iter().map(|p| p.size).sum(),
        name: copy.edition.clone().unwrap_or(stem),
        is_remote: false,
        e_tag: hex(copy.id),
        run_time_ticks: copy.duration.map(|d| d * TICKS_PER_MS),
        read_at_native_framerate: false,
        ignore_dts: false,
        ignore_index: false,
        gen_pts_input: false,
        supports_transcoding: true,
        supports_direct_stream: one_file,
        supports_direct_play: one_file,
        is_infinite_stream: false,
        requires_opening: false,
        requires_closing: false,
        requires_looping: false,
        supports_probing: true,
        video_type: "VideoFile",
        media_streams: streams,
        media_attachments: [],
        formats: [],
        bitrate: info.as_ref().and_then(|i| i.bitrate),
        required_http_headers: BTreeMap::new(),
        transcoding_sub_protocol: "http",
        transcoding_url: None,
        transcoding_container: None,
        // The tracks the server plays unless asked: apps ask for them by
        // name.
        default_audio_stream_index: audio.map(|s| s.index),
        // Only the person's: apps send it back as the track asked for,
        // which a forced or flagged track isn't.
        default_subtitle_stream_index: subtitle.filter(|s| s.theirs).map(|s| s.track.index),
    }
}

/// Jellyfin's codec names: FFprobe's, but a few.
fn codec_name(codec: &str) -> String {
    match codec {
        "subrip" => "srt".into(),
        "hdmv_pgs_subtitle" => "pgssub".into(),
        "dvd_subtitle" => "dvdsub".into(),
        "dvb_subtitle" => "dvbsub".into(),
        c => c.to_ascii_lowercase(),
    }
}

/// Jellyfin's name for a video's dynamic range (`VideoRangeType`).
pub(crate) fn range_type(s: &MediaStream) -> &'static str {
    let plus = s.hdr10plus == Some(true);
    match s.dynamic_range.unwrap_or_default() {
        DynamicRange::Sdr => "SDR",
        DynamicRange::Hdr10 => "HDR10",
        DynamicRange::Hdr10plus => "HDR10Plus",
        DynamicRange::Hlg => "HLG",
        DynamicRange::DolbyVision => match (s.dv_profile, s.dv_bl_compat) {
            (Some(7), _) if plus => "DOVIWithELHDR10Plus",
            (Some(7), _) => "DOVIWithEL",
            (_, Some(1 | 6)) if plus => "DOVIWithHDR10Plus",
            (_, Some(1 | 6)) => "DOVIWithHDR10",
            (_, Some(2)) => "DOVIWithSDR",
            (_, Some(4)) => "DOVIWithHLG",
            _ => "DOVI",
        },
    }
}

pub(crate) fn stream_title(s: &MediaStream) -> String {
    let mut parts: Vec<String> = Vec::new();
    match s.kind {
        StreamKind::Video => {
            if let Some(height) = s.height {
                parts.push(match height {
                    h if h >= 2000 => "4K".into(),
                    h if h >= 1000 => "1080p".into(),
                    h if h >= 700 => "720p".into(),
                    h => format!("{h}p"),
                });
            }
            parts.push(codec_name(&s.codec).to_uppercase());
            if s.dynamic_range.is_some_and(DynamicRange::is_hdr) {
                parts.push(range_type(s).to_owned());
            }
        }
        StreamKind::Audio | StreamKind::Subtitle => {
            parts.push(s.language.clone().unwrap_or_else(|| "Unknown".into()));
            parts.push(codec_name(&s.codec).to_uppercase());
            match (s.kind, s.channels) {
                (StreamKind::Audio, Some(1)) => parts.push("Mono".into()),
                (StreamKind::Audio, Some(2)) => parts.push("Stereo".into()),
                (StreamKind::Audio, Some(6)) => parts.push("5.1".into()),
                (StreamKind::Audio, Some(8)) => parts.push("7.1".into()),
                (StreamKind::Audio, Some(n)) => parts.push(format!("{n} ch")),
                _ => {}
            }
            if s.forced {
                parts.push("Forced".into());
            }
            // Jellyfin's streams have no flag for these: a track the file
            // marks so, but titles otherwise, says so here.
            if s.is_audio_description() && !s.titled_audio_description() {
                parts.push("Audio Description".into());
            }
            if s.is_commentary() && !s.titled_commentary() {
                parts.push("Commentary".into());
            }
        }
    }
    let base = parts.join(" - ");
    match &s.title {
        Some(title) if !title.trim().is_empty() && s.kind != StreamKind::Video => format!("{title} - {base}"),
        _ => base,
    }
}

fn stream(s: &MediaStream) -> Stream {
    let text = s.kind == StreamKind::Subtitle
        && s.text_based.unwrap_or_else(|| transcoder_api::is_text_subtitle_codec(&s.codec));
    let video = s.kind == StreamKind::Video;
    let hdr = s.dynamic_range.is_some_and(DynamicRange::is_hdr);
    Stream {
        kind: match s.kind {
            StreamKind::Video => "Video",
            StreamKind::Audio => "Audio",
            StreamKind::Subtitle => "Subtitle",
        },
        index: s.index,
        codec: codec_name(&s.codec),
        probe_codec: s.codec.clone(),
        language: s.language.clone(),
        title: s.title.clone(),
        display_title: stream_title(s),
        is_default: s.default,
        is_forced: s.forced,
        is_hearing_impaired: s.is_hearing_impaired(),
        is_interlaced: s.interlaced.unwrap_or(false),
        is_external: s.external,
        is_text_subtitle_stream: text,
        // `PlaybackInfo` says which one comes beside the stream.
        supports_external_stream: false,
        profile: s.profile.clone(),
        level: s.level.map(|l| l as f64),
        width: s.width,
        height: s.height,
        bit_rate: s.bitrate,
        // The depth the server decides by, where the probe gave none: apps
        // decide (which version plays as it is, what a download takes) and
        // label by this field.
        bit_depth: if video { s.video_bit_depth() } else { s.bit_depth },
        real_frame_rate: s.frame_rate,
        average_frame_rate: s.frame_rate,
        pixel_format: s.pix_fmt.clone(),
        video_range: match (video, hdr) {
            (false, _) => "Unknown",
            (true, true) => "HDR",
            (true, false) => "SDR",
        },
        video_range_type: if video { range_type(s) } else { "Unknown" },
        audio_spatial_format: "None",
        channels: s.channels,
        channel_layout: s.channel_layout.clone(),
        sample_rate: s.sample_rate,
        // Listed, a track of the file's shows from it; how a file beside it
        // comes is for `PlaybackInfo` to say.
        delivery_method: (s.kind == StreamKind::Subtitle && !s.external).then_some("Embed"),
        delivery_url: None,
    }
}

/// The picture kinds apps ask for, as the catalog names them.
pub(crate) fn picture_kind(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "primary" => "poster",
        "backdrop" => "backdrop",
        "logo" => "logo",
        "thumb" => "thumb",
        "banner" => "banner",
        "disc" => "disc",
        _ => return None,
    })
}

/// `/Items/{id}/Images/{kind}`: a work's chosen picture (an episode's
/// `Primary` is its still), at the size asked for ([`crate::pictures`]).
/// Apps load pictures without a token, as Jellyfin lets them: a work's id
/// opens its pictures and nothing else. With a token, as some apps send, a
/// work its profile doesn't see has no pictures.
async fn image(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    headers: HeaderMap,
    Path((id, kind)): Path<(String, String)>,
    q: Q,
) -> JfResult<Response> {
    picture(&jellyfin, caller, &id, &kind, &q, &headers).await
}

async fn image_at(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    headers: HeaderMap,
    Path((id, kind, index)): Path<(String, String, String)>,
    q: Q,
) -> JfResult<Response> {
    if index != "0" {
        return Err(JfError::NotFound);
    }
    picture(&jellyfin, caller, &id, &kind, &q, &headers).await
}

async fn picture(
    jellyfin: &Jellyfin,
    caller: MaybeCaller,
    id: &str,
    kind: &str,
    q: &Q,
    headers: &HeaderMap,
) -> JfResult<Response> {
    let Some(kind) = picture_kind(kind) else { return Err(JfError::NotFound) };
    // A version's media source's id opens its work's pictures: with a token
    // it was given to, or alone while that sign-in works.
    let work = match &caller.0 {
        Some(caller) => jellyfin.item_named(caller.token.id, id).map(|item| item.id),
        None => jellyfin.source_pictured(id).await?.or_else(|| parse(id)),
    };
    let work = work.ok_or(JfError::NotFound)?;
    // A program matched to a work has the work's pictures.
    let work = crate::live_tv::program_work(jellyfin, work).unwrap_or(work);
    // A collection's, a box set's or a playlist's cover or backdrop.
    if let Some((cover, tagged)) = crate::lists::list_picture(jellyfin, caller.0.as_ref(), work, kind, q).await? {
        let Some(blobs) = &jellyfin.inner.blobs else { return Err(JfError::NotFound) };
        let hash = match metadata::cover::hash(&jellyfin.inner.catalog, blobs, &cover).await {
            Ok(Some(hash)) => hash,
            Ok(None) => return Err(JfError::NotFound),
            Err(err) => {
                tracing::error!(%work, "can't make a cover: {err}");
                return Err(JfError::Internal);
            }
        };
        return served_as(blobs, &hash, tagged, q, headers).await;
    }
    // A channel's logo is its primary picture.
    if kind == "poster"
        && let Some(logo) = crate::live_tv::logo(jellyfin, &caller, work, q).await?
    {
        return Ok(logo);
    }
    let Some(blobs) = &jellyfin.inner.blobs else { return Err(JfError::NotFound) };
    let catalog = &jellyfin.inner.catalog;
    if kind == "poster"
        && let Some(photo) = person_photo(jellyfin, caller.0.as_ref(), work).await?
    {
        return served(blobs, &photo, q, headers).await;
    }
    if let Some(caller) = caller.0
        && !catalog.sees(&caller.limits.access, work).await?
    {
        return Err(JfError::NotFound);
    }
    let mut picture = catalog.chosen_picture(work, kind).await?;
    // An episode's primary picture is its still. (A season's parent is its
    // show; an episode's, its season.)
    if picture.is_none()
        && kind == "poster"
        && catalog.parents(&[work]).await?.get(&work).is_some_and(|(parent, show)| parent != show)
    {
        picture = catalog.chosen_picture(work, "thumb").await?;
    }
    let picture = picture.ok_or(JfError::NotFound)?;
    served(blobs, &picture, q, headers).await
}

/// A person's photo, when `id` is a person: seen through their works with
/// a token, as a work's picture is by its id alone without one.
async fn person_photo(jellyfin: &Jellyfin, caller: Option<&Caller>, id: Uuid) -> JfResult<Option<catalog::Picture>> {
    let catalog = &jellyfin.inner.catalog;
    let Some(photo) = catalog.person_photo(id).await? else { return Ok(None) };
    if let Some(caller) = caller {
        let counts = catalog.people_counts(&caller.limits.access, &[id]).await?;
        if counts.get(&id).is_none_or(|n| *n == 0) {
            return Err(JfError::NotFound);
        }
    }
    Ok(Some(photo))
}

/// `/Persons/{name}/Images/{kind}`: the photo of someone credited in what
/// the profile sees, by their name. Genres and studios, which Jellyfin
/// has such routes for too, have no pictures, so no route answers theirs.
async fn named_image(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    headers: HeaderMap,
    Extension(asked): Extension<AsAsked>,
    Path((_, kind)): Path<(String, String)>,
    q: Q,
) -> JfResult<Response> {
    named_photo(&jellyfin, caller, &asked, &kind, &q, &headers).await
}

async fn named_image_at(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    headers: HeaderMap,
    Extension(asked): Extension<AsAsked>,
    Path((_, kind, index)): Path<(String, String, String)>,
    q: Q,
) -> JfResult<Response> {
    if index != "0" {
        return Err(JfError::NotFound);
    }
    named_photo(&jellyfin, caller, &asked, &kind, &q, &headers).await
}

/// Without a token, nobody has a photo here: an id is only known from the
/// server, but anyone can guess a name (or work out the tag of a photo
/// that's public elsewhere), and learn who is in titles hidden from them.
async fn named_photo(
    jellyfin: &Jellyfin,
    caller: MaybeCaller,
    asked: &AsAsked,
    kind: &str,
    q: &Q,
    headers: &HeaderMap,
) -> JfResult<Response> {
    // The name as it was asked for: the path routed is in lowercase.
    let name = asked.part(1).ok_or(JfError::NotFound)?;
    let (Some(caller), Some("poster")) = (caller.0, picture_kind(kind)) else { return Err(JfError::NotFound) };
    let Some(blobs) = &jellyfin.inner.blobs else { return Err(JfError::NotFound) };
    let photo = jellyfin.inner.catalog.person_photo_named(&caller.limits.access, &name).await?;
    served(blobs, &photo.ok_or(JfError::NotFound)?, q, headers).await
}

/// A picture from the blob store, at the size asked for.
async fn served(blobs: &metadata::Blobs, picture: &catalog::Picture, q: &Q, headers: &HeaderMap) -> JfResult<Response> {
    let tagged = q.get("tag").is_some_and(|t| t == tag(&picture.hash));
    served_as(blobs, &picture.hash, tagged, q, headers).await
}

/// The picture `hash` from the blob store, at the size asked for: kept for
/// good when it was asked for by the tag it has now.
async fn served_as(
    blobs: &metadata::Blobs,
    hash: &str,
    tagged: bool,
    q: &Q,
    headers: &HeaderMap,
) -> JfResult<Response> {
    crate::pictures::Asked { ask: crate::pictures::ask(q), source: hash, tagged, headers }.served(blobs).await
}

#[cfg(test)]
mod tests {
    use catalog::Resume;

    use super::*;

    #[test]
    fn a_track_marked_as_audio_description_says_so_once() {
        let audio = |title: Option<&str>| MediaStream {
            index: 1,
            kind: StreamKind::Audio,
            codec: "aac".into(),
            language: Some("eng".into()),
            title: title.map(str::to_owned),
            channels: Some(2),
            audio_description: true,
            ..Default::default()
        };
        assert_eq!(stream_title(&audio(None)), "eng - AAC - Stereo - Audio Description");
        assert_eq!(stream_title(&audio(Some("Audio Description"))), "Audio Description - eng - AAC - Stereo");
    }

    #[test]
    fn marked_commentary_and_sdh_reach_the_apps() {
        let commentary = MediaStream {
            kind: StreamKind::Audio,
            codec: "aac".into(),
            channels: Some(2),
            commentary: true,
            ..Default::default()
        };
        assert_eq!(stream_title(&commentary), "Unknown - AAC - Stereo - Commentary");
        let sdh = MediaStream {
            kind: StreamKind::Subtitle,
            codec: "subrip".into(),
            hearing_impaired: true,
            ..Default::default()
        };
        assert!(stream(&sdh).is_hearing_impaired, "as the file marks it");
        let titled = MediaStream { title: Some("English SDH".into()), hearing_impaired: false, ..sdh };
        assert!(stream(&titled).is_hearing_impaired, "as its title says");
    }

    #[test]
    fn apps_get_the_depth_the_server_decides_by() {
        // HDR HEVC ffprobe gave no depth or profile for: 10 bits to the
        // server ([`MediaStream::video_bit_depth`]), so to the apps too,
        // which decide and label by `BitDepth`.
        let video = |codec: &str, depth: Option<i64>| MediaStream {
            kind: StreamKind::Video,
            codec: codec.into(),
            bit_depth: depth,
            dynamic_range: Some(DynamicRange::DolbyVision),
            ..Default::default()
        };
        assert_eq!(stream(&video("hevc", None)).bit_depth, Some(10));
        // The probe's depth stands, and other codecs and streams get none
        // made up.
        assert_eq!(stream(&video("hevc", Some(8))).bit_depth, Some(8));
        assert_eq!(stream(&video("h264", None)).bit_depth, None);
        let audio = MediaStream { kind: StreamKind::Audio, ..video("hevc", None) };
        assert_eq!(stream(&audio).bit_depth, None);
    }

    #[test]
    fn the_watch_state_reads_as_apps_read_it() {
        let data = PeopleData {
            watched: false,
            times_watched: 0,
            last_watched: None,
            held: None,
            hidden: false,
            resume: Some(Resume { position: 600_000, duration: Some(6_000_000), updated: 1_000 }),
            listed: None,
            rating: None,
        };
        let read = user_data("ab", Some(&data), None);
        assert!(!read.is_favorite && read.likes.is_none());
        let own = PeopleData { listed: Some(5), rating: Some(6), ..data.clone() };
        let read = user_data("ab", Some(&own), None);
        assert!(read.is_favorite);
        assert_eq!((read.rating, read.likes), (Some(6.0), Some(false)), "6 isn't a like");
        let read = user_data("ab", Some(&PeopleData { rating: Some(7), ..data.clone() }), None);
        assert_eq!(read.likes, Some(true));
        assert_eq!(read.playback_position_ticks, 6_000_000_000);
        assert_eq!(read.played_percentage, Some(10.0));
        assert!(!read.played);
        let none = user_data("ab", None, Some(1000));
        assert_eq!(none.playback_position_ticks, 0);
        assert_eq!(none.played_percentage, None);
    }

    #[test]
    fn containers_and_codecs_take_jellyfins_names() {
        assert_eq!(container_name("matroska,webm"), "mkv");
        assert_eq!(container_name("mov,mp4,m4a"), "mp4");
        assert_eq!(container_name("mp4"), "mp4");
        assert_eq!(codec_name("subrip"), "srt");
        assert_eq!(codec_name("HEVC"), "hevc");
    }
}
