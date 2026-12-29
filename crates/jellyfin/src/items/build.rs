//! Writing an item as apps read it (jellyfin.md#what-maps-to-what): a
//! work's, with what `Fields` asks for, its watch state and its pictures;
//! a person's, a genre's or a studio's; and a folder's of works.

use std::collections::{BTreeMap, HashMap};

use catalog::{PeopleData, PersonDetail};
use uuid::Uuid;

use super::asked::media_of;
use super::images::{Pictures, aspect};
use super::sources::sources;
use super::{Item, Listed, NameId, Person, TICKS_PER_MS, UserData, named, tag};
use crate::client::Q;
use crate::ids::hex;
use crate::shows::{self, Tree};
use crate::users::iso;
use crate::{Caller, Jellyfin, JfError, JfResult};

/// `work`'s user data as an item of it carries: a show's and a season's
/// played by their episodes, with the profile's My List and rating.
pub(crate) async fn item_user_data(jellyfin: &Jellyfin, caller: &Caller, work: Uuid) -> JfResult<UserData> {
    let found = named(jellyfin, caller, &[work]).await?;
    let item = build(jellyfin, caller, found, Fields::default()).await?.into_iter().next().ok_or(JfError::NotFound)?;
    item.user_data.ok_or(JfError::NotFound)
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
        let mut image_tags = Some(BTreeMap::new());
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
            ..Item::with_images()
        }
    }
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
    tags: bool,
    studios: bool,
    people: bool,
    taglines: bool,
    omit_user_data: bool,
    omit_images: bool,
}

impl Fields {
    pub(crate) fn of(q: &Q) -> Self {
        let asked = q.list("Fields");
        let has = |name: &str| asked.iter().any(|f| f.eq_ignore_ascii_case(name));
        Self {
            sources: has("MediaSources"),
            trickplay: has("Trickplay"),
            genres: has("Genres"),
            tags: has("Tags"),
            studios: has("Studios"),
            people: has("People"),
            taglines: has("Taglines"),
            omit_user_data: q.flag("EnableUserData") == Some(false),
            omit_images: q.flag("EnableImages") == Some(false),
        }
    }

    /// Every field, as an item opened by its id has.
    pub(crate) fn all() -> Self {
        Self {
            sources: true,
            trickplay: true,
            genres: true,
            tags: true,
            studios: true,
            people: true,
            taglines: true,
            ..Self::default()
        }
    }
}

impl Listed {
    pub(super) fn item_type(&self) -> Option<&'static str> {
        match self.kind.as_str() {
            "movie" => Some("Movie"),
            "show" => Some("Series"),
            "season" => Some("Season"),
            "episode" => Some("Episode"),
            _ => None,
        }
    }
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
    let facts = catalog.work_facts(&ids).await?;
    let details = catalog.work_details(&ids).await?;
    let pictures = if fields.omit_images {
        Pictures::default()
    } else {
        let mut with_shows = ids.clone();
        with_shows.extend(works.iter().filter_map(Listed::show));
        with_shows.sort_unstable();
        with_shows.dedup();
        Pictures::of(jellyfin, &with_shows).await?
    };
    let data =
        if fields.omit_user_data { HashMap::new() } else { catalog.people_data(caller.token.profile, &ids).await? };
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
            kind: work.item_type().unwrap_or("Movie"),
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
            ..if fields.omit_images { Item::default() } else { Item::with_images() }
        };
        if !fields.omit_images && work.kind != "episode" {
            insert(&mut item.image_tags, "Primary", pictures.poster(work.id));
            item.backdrop_image_tags = Some(pictures.backdrop(work.id).into_iter().collect());
            item.primary_image_aspect_ratio = aspect(pictures.posters.get(&work.id));
        }
        let detail = details.get(&work.id);
        if fields.tags {
            item.tags = Some(facts.map(|f| f.tags.clone()).unwrap_or_default());
        }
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
                item.is_folder = true;
                item.original_title = facts.and_then(|f| f.original_title.clone()).filter(|t| *t != work.title);
                item.premiere_date = premiere(facts.and_then(|f| f.date.as_deref()));
                item.status = match facts.and_then(|f| f.status.as_deref()) {
                    Some("continuing") => Some("Continuing"),
                    Some("ended" | "canceled") => Some("Ended"),
                    _ => None,
                };
                // A show standing for its newest episodes counts them, as
                // Jellyfin's Latest does.
                item.child_count = Some(work.count.unwrap_or(counts.seasons));
                item.user_data = (!fields.omit_user_data)
                    .then(|| episode_counts(&id, counts.here, counts.watched).with_own(data.get(&work.id)));
                insert(&mut item.image_tags, "Logo", pictures.logo(work.id));
                insert(&mut item.image_tags, "Thumb", pictures.thumb(work.id));
            }
            "season" => {
                let Some(season) = &work.season else { continue };
                item.is_folder = true;
                item.index_number = Some(season.number);
                item.parent_id = Some(hex(season.show));
                item.series_id = Some(hex(season.show));
                item.series_name = Some(season.show_title.clone());
                item.overview = season.summary.clone().or(item.overview);
                item.premiere_date = premiere(season.date.as_deref());
                item.child_count = Some(season.here);
                item.user_data = (!fields.omit_user_data)
                    .then(|| episode_counts(&id, season.here, season.watched).with_own(data.get(&work.id)));
                if season.here == 0 {
                    item.location_type = Some("Virtual");
                }
                insert(&mut item.image_tags, "Thumb", pictures.thumb(work.id));
                pictures.of_show(&mut item, season.show);
            }
            "episode" => {
                let Some(episode) = &work.episode else { continue };
                let row = &episode.row;
                let duration = durations.get(&work.id).copied().or(row.duration);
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
                item.user_data = (!fields.omit_user_data).then(|| user_data(&id, data.get(&work.id), duration));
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
                item.can_download = caller.downloads();
                item.original_title = facts.and_then(|f| f.original_title.clone()).filter(|t| *t != work.title);
                item.premiere_date = premiere(facts.and_then(|f| f.date.as_deref()));
                item.run_time_ticks = duration.map(|d| d * TICKS_PER_MS);
                item.video_type = Some("VideoFile");
                item.user_data = (!fields.omit_user_data).then(|| user_data(&id, data.get(&work.id), duration));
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
pub(crate) fn person_item(jellyfin: &Jellyfin, person: &PersonDetail, tmdb: Option<String>) -> Item {
    let mut item = Item {
        name: person.name.clone(),
        server_id: jellyfin.server_id(),
        id: hex(person.id),
        sort_name: Some(person.name.to_lowercase()),
        overview: person.biography.clone(),
        provider_ids: tmdb.map(|id| BTreeMap::from([("Tmdb", id)])),
        premiere_date: premiere(person.born.as_deref()),
        end_date: premiere(person.died.as_deref()),
        production_locations: person.birthplace.clone().map(|b| vec![b]),
        kind: "Person",
        media_type: "Unknown",
        location_type: Some("FileSystem"),
        ..Item::with_images()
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
        ..Item::with_images()
    }
}

fn insert(tags: &mut Option<BTreeMap<&'static str, String>>, kind: &'static str, tag: Option<String>) {
    if let (Some(tags), Some(tag)) = (tags, tag) {
        tags.insert(kind, tag);
    }
}

/// Jellyfin reports an empty show or season as complete and gives a
/// percentage even when every episode is unplayed.
fn episode_counts(id: &str, here: i64, watched: i64) -> UserData {
    let mut data = folder_data(id, here, watched);
    data.played = super::all_played(here, watched);
    if here > 0 {
        data.played_percentage.get_or_insert(0.0);
    }
    data
}

fn folder_data(id: &str, here: i64, watched: i64) -> UserData {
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
    let length = resume.and_then(|r| r.duration).or(duration).filter(|d| *d > 0);
    let mut result = UserData {
        playback_position_ticks: 0,
        play_count: 0,
        is_favorite: false,
        played: watched,
        key: id.to_owned(),
        item_id: id.to_owned(),
        last_played_date: None,
        played_percentage: None,
        unplayed_item_count: None,
        rating: None,
        likes: None,
    }
    .with_own(data);
    let ticks = result.playback_position_ticks;
    result.played_percentage =
        length.filter(|_| ticks > 0).map(|d| ticks as f64 / (d as f64 * TICKS_PER_MS as f64) * 100.0);
    result
}

#[cfg(test)]
mod tests {
    use catalog::Resume;

    use super::*;

    #[test]
    fn the_watch_state_reads_as_apps_read_it() {
        let data = PeopleData {
            item_play: None,
            item_rating: None,
            item_favorite: false,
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
}
