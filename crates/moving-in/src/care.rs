//! The library's care (moving-in.md#the-librarys-care): the steps after
//! finding that bring what the household did to its library in Plex. Each
//! reads Plex again for what it needs, finds Plex's titles among the works
//! `finding` found (a show or a season through its episodes), and keeps
//! what it brought in `moving_in_brought`, so moving in again brings what
//! changed and nothing twice, and never undoes what was changed here since.
//!
//! - **collections**: each library's, in Plex's order, smart ones with
//!   their filters translated ([`crate::filters`]) or, where a part can't
//!   be, as Plex lists them now; their sort titles, summaries and posters;
//!   and the rows Plex promoted them to.
//! - **playlists**: each person's video playlists, as that person.
//! - **edits**: the fields Plex locks, as the owner's, and Plex's labels.
//! - **artwork**: posters, backgrounds and logos chosen or uploaded on Plex.
//! - **markers**: Plex's intro and credits markers, and its dates added
//!   (read with them), where earlier.
//!
//! Each step goes library by library (person by person for playlists),
//! saving as it goes, so a stop goes on from the next.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use catalog::{
    Access, CatalogError, Collection, CollectionChange, CollectionKind, MarkersBrought as Markers, NewCollection,
    RowPlace, RuleScope, SmartRule,
};
use integrations::Secret;
use jobs::{JobCx, JobError};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::MovingIn;
use crate::filters::{self, Collections, Tags};
use crate::plex::{self, Item, PlexError, PlexServer};
use crate::run::{ASK_AGAIN, Reached, Step, all_items, brought, failed};
use crate::store::{self, Run};
use crate::types::{BroughtAs, CollectionBrought, Differs, MoveStateName, NotKept, PlaylistBrought};

/// The labels a tool puts on the collections it keeps on Plex, by the
/// tool's own names for itself: kept as collections like any, marked so.
const TOOL_LABELS: &[&str] = &["Kometa", "PMM"];
/// The label a tool puts on works whose posters it drew overlays on: the
/// label stays behind, and so does the poster, so the tool draws them
/// again here rather than on top of its own.
const OVERLAY_LABEL: &str = "Overlay";
/// How many copies' markers are written at once: a stop, and what else
/// writes, waits for no more.
const MARKED_AT_ONCE: usize = 100;
/// How long after making a collection a move kept before when it last
/// changed one may have changed it last: its titles added, its order.
const MADE_WITHIN_MS: i64 = 10 * 60 * 1000;

/// Why a part of a step can't go on now.
pub(crate) enum Halt {
    /// It waits (for a sign-in, or for Plex), then goes on from where it was.
    Wait(Step),
    Failed(JobError),
}

impl From<JobError> for Halt {
    fn from(err: JobError) -> Self {
        Self::Failed(err)
    }
}

impl From<CatalogError> for Halt {
    fn from(err: CatalogError) -> Self {
        Self::Failed(failed(err))
    }
}

impl From<db::DbError> for Halt {
    fn from(err: db::DbError) -> Self {
        Self::Failed(failed(err))
    }
}

/// Plex's answer, or how the step waits: for a sign-in when Plex refuses
/// the server's token (`refused_waits`; a person's token refused is that
/// person's alone), for Plex when it can't be reached. What Plex can't
/// answer (gone, unreadable, or that one thing refused) is none, and the
/// step goes on past it.
fn plex_ok<T>(answer: Result<T, PlexError>, refused_waits: bool) -> Result<Option<T>, Halt> {
    match answer {
        Ok(v) => Ok(Some(v)),
        Err(PlexError::Refused) if refused_waits => Err(Halt::Wait(Step::Wait(ASK_AGAIN, Some("sign_in")))),
        Err(PlexError::Unreachable(err)) => {
            tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
            Err(Halt::Wait(Step::Wait(ASK_AGAIN, Some("plex"))))
        }
        Err(err) => {
            tracing::warn!("a part of Plex can't be read while moving in, and stays behind: {err}");
            Ok(None)
        }
    }
}

/// Notes a whole part Plex wouldn't give (`collections_unread`), once.
fn unread<T>(run: &mut Run, code: &str, answer: Option<T>) -> T
where
    T: Default,
{
    answer.unwrap_or_else(|| {
        note_unread(run, code);
        T::default()
    })
}

fn note_unread(run: &mut Run, code: &str) {
    if !run.progress.care.problems.iter().any(|p| p == code) {
        run.progress.care.problems.push(code.to_owned());
    }
}

/// A step's outcome from a part's. A library (or person) halted partway
/// is done again from its start, so what it counted so far is put back
/// as it was (`$before`): nothing is counted twice, and what it made is
/// found again as made by this move ([`MovingIn::made_by_this_move`]).
macro_rules! halted {
    ($run:ident, $before:ident, $e:expr) => {
        match $e {
            Ok(v) => v,
            Err(halt) => {
                $run.progress = $before;
                return match halt {
                    Halt::Wait(step) => Ok(step),
                    Halt::Failed(err) => Err(err),
                };
            }
        }
    };
}

/// Tells [`MovingIn::ratings_written`] of a library as it's dropped, once
/// something was written there ([`RatingsTold::writing`]).
struct RatingsTold<'a> {
    moving_in: &'a MovingIn,
    library: Uuid,
    written: std::sync::atomic::AtomicBool,
}

impl<'a> RatingsTold<'a> {
    fn new(moving_in: &'a MovingIn, library: Uuid) -> Self {
        Self { moving_in, library, written: std::sync::atomic::AtomicBool::new(false) }
    }

    /// A rating, a field beside it, its country or a label was written.
    fn writing(&self, work: Uuid) {
        self.moving_in.inner.works_written.send(work);
        self.written.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Drop for RatingsTold<'_> {
    fn drop(&mut self) {
        if *self.written.get_mut() {
            self.moving_in.tell_ratings_written(self.library);
        }
    }
}

/// The titles found, by Plex's rating keys: movies, episodes and tracks by
/// their own, and shows and seasons through their episodes.
pub(crate) struct Found {
    works: HashMap<String, Uuid>,
    copies: HashMap<String, Uuid>,
}

impl Found {
    fn work(&self, key: &str) -> Option<Uuid> {
        self.works.get(key).copied()
    }
}

/// A Plex library brought: its key, its kind, and the library here.
struct Brought {
    section: String,
    kind: String,
    library: Uuid,
}

/// The Plex libraries whose titles were read, into a library here.
fn sections(run: &Run) -> Vec<Brought> {
    run.choices
        .libraries
        .iter()
        .filter(|c| run.progress.sections_read.contains(&c.section))
        .filter_map(|c| {
            let progress = run.progress.libraries.iter().find(|l| l.section == c.section)?;
            if progress.problem.is_some() {
                return None;
            }
            Some(Brought { section: c.section.clone(), kind: c.kind.clone(), library: progress.library? })
        })
        .collect()
}

fn sign_in() -> Step {
    Step::Wait(ASK_AGAIN, Some("sign_in"))
}

fn plex_down() -> Step {
    Step::Wait(ASK_AGAIN, Some("plex"))
}

fn not_kept(part: &str, why: &str, words: &str) -> NotKept {
    NotKept { part: part.to_owned(), why: why.to_owned(), words: words.to_owned() }
}

/// Whether a collection on Plex is marked as kept by a tool.
fn by_a_tool(item: &Item) -> bool {
    item.labels.iter().any(|l| TOOL_LABELS.iter().any(|t| l.tag.trim().eq_ignore_ascii_case(t)))
}

fn has_overlay(item: &Item) -> bool {
    item.labels.iter().any(|l| l.tag.trim().eq_ignore_ascii_case(OVERLAY_LABEL))
}

/// Whether a playlist here is smart, its rule readable by this version or
/// not.
fn is_smart(playlist: &catalog::Playlist) -> bool {
    playlist.rule.is_some() || playlist.unreadable.is_some()
}

/// The fields Plex has locked on an item, read whole: listings leave them
/// out.
fn locked(item: &Item) -> HashSet<&str> {
    item.fields.iter().filter(|f| f.locked).map(|f| f.name.as_str()).collect()
}

/// A content rating without the country Plex writes before it (`gb/15`).
fn without_country(rating: &str) -> &str {
    match rating.split_once('/') {
        Some((country, rest)) if country.len() == 2 && country.chars().all(|c| c.is_ascii_alphabetic()) => rest,
        _ => rating,
    }
}

/// The rating keys of the items listed that were found here, each once, to
/// read whole.
fn found_keys<'a>(found: &Found, items: &'a [Item]) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    items.iter().map(|i| i.rating_key.as_str()).filter(|k| found.work(k).is_some() && seen.insert(*k)).collect()
}

/// The country of a rating Plex gives with one (`gb/15`): two letters
/// before a slash.
fn plex_rating_country(rating: &str) -> Option<&str> {
    let (country, _) = rating.split_once('/')?;
    (country.len() == 2 && country.bytes().all(|b| b.is_ascii_alphabetic())).then_some(country)
}

/// A picture as kept: its hash, and its size where it can be read.
type Picture = (String, Option<u32>, Option<u32>);

/// What an earlier move made from a Plex collection or playlist, as here
/// now.
enum Here<T> {
    Found(T),
    /// Removed here since: it stays removed.
    Removed,
    None,
}

/// Only the locked picture paths travel from edits to artwork. They
/// stay in this job, so a restart reads the locks again.
#[derive(Default)]
pub(crate) struct Artwork {
    pictures: Vec<(Uuid, &'static str, String)>,
    overlays: u64,
    /// Whether Plex wouldn't give some of the locks.
    unread: bool,
}

impl Artwork {
    fn remember(&mut self, work: Uuid, item: &Item, locked: &HashSet<&str>) {
        let logo = item.images.iter().find(|i| i.kind == "clearLogo").map(|i| i.url.as_str());
        for (field, kind, path) in [
            ("thumb", "poster", item.thumb.as_deref()),
            ("art", "backdrop", item.art.as_deref()),
            ("clearLogo", "logo", logo),
        ] {
            if !locked.contains(field) {
                continue;
            }
            if kind == "poster" && has_overlay(item) {
                self.overlays += 1;
            } else if let Some(path) = path {
                self.pictures.push((work, kind, path.to_owned()));
            }
        }
    }
}

/// What became of one picture.
enum PictureBrought {
    Brought,
    /// The same as before.
    Same,
    /// Chosen (or cleared) here since: it stays.
    KeptHere,
    Unreadable,
}

impl MovingIn {
    /// What this same move made from Plex's `key` before it halted partway
    /// through the library or person, as it was then, and whether it was
    /// finished (a collection's or playlist's titles all added).
    async fn made_by_this_move<T: serde::de::DeserializeOwned>(
        &self,
        run: &Run,
        kind: &str,
        key: &str,
    ) -> Result<Option<(T, bool)>, Halt> {
        let Some(thing) = self.inner.store.brought_thing(&run.server_id, kind, key).await? else { return Ok(None) };
        let Some(value) = thing.value.and_then(|v| serde_json::from_str::<Value>(&v).ok()) else { return Ok(None) };
        if value["run"].as_str() != Some(run.id.to_string().as_str()) {
            return Ok(None);
        }
        let done = value["done"].as_bool().unwrap_or(false);
        Ok(serde_json::from_value(value["outcome"].clone()).ok().map(|o| (o, done)))
    }

    /// Keeps what Plex's `key` became here, unless the run was picked up
    /// since ([`Self::write`]).
    async fn keep_brought(
        &self,
        run: &Run,
        kind: &str,
        key: &str,
        target: Option<Uuid>,
        value: Option<&str>,
    ) -> Result<(), Halt> {
        Ok(self.write(run, self.inner.store.set_brought(&run.server_id, kind, key, target, value)).await??)
    }

    /// Keeps what Plex's `key` became, by this move, in `container` (its
    /// library, or its profile), for moving in again; `done` once it's
    /// finished.
    #[expect(clippy::too_many_arguments, reason = "what a record of it holds")]
    async fn set_made<T: serde::Serialize>(
        &self,
        run: &Run,
        kind: &str,
        key: &str,
        target: Uuid,
        container: Uuid,
        outcome: &T,
        done: bool,
    ) -> Result<(), Halt> {
        let value = json!({
            "run": run.id.to_string(), "container": container.to_string(), "outcome": outcome, "done": done,
        })
        .to_string();
        self.keep_brought(run, kind, key, Some(target), Some(&value)).await
    }

    /// Keeps, before Plex's `key` is made in `container`, that this move is
    /// making it: halted between making it and keeping what it became, the
    /// move finds it by its title and finishes it, rather than taking it
    /// for one found again.
    async fn set_making<T: serde::Serialize>(
        &self,
        run: &Run,
        kind: &str,
        key: &str,
        container: Uuid,
        outcome: &T,
    ) -> Result<(), Halt> {
        let value = json!({
            "run": run.id.to_string(), "container": container.to_string(), "outcome": outcome, "done": false,
        })
        .to_string();
        self.keep_brought(run, kind, key, None, Some(&value)).await
    }

    /// The library or profile an earlier move made Plex's `key` in.
    fn container_of(thing: &store::BroughtThing) -> Option<Uuid> {
        let value: Value = serde_json::from_str(thing.value.as_deref()?).ok()?;
        value["container"].as_str()?.parse().ok()
    }

    /// The titles found, by Plex's rating keys.
    async fn found_map(&self, run: &Run) -> Result<Found, JobError> {
        let titles = self.inner.store.found_titles(run.id).await.map_err(failed)?;
        let mut works = HashMap::with_capacity(titles.len());
        let mut copies = HashMap::new();
        // One episode of each show and season, for the show's and season's
        // works.
        let mut shows: HashMap<String, Uuid> = HashMap::new();
        let mut seasons: HashMap<String, Uuid> = HashMap::new();
        for t in &titles {
            works.insert(t.rating_key.clone(), t.work);
            if let Some(copy) = t.copy {
                copies.insert(t.rating_key.clone(), copy);
            }
            if let Some(show) = &t.show_key {
                shows.entry(show.clone()).or_insert(t.work);
            }
            if let Some(season) = &t.season_key {
                seasons.entry(season.clone()).or_insert(t.work);
            }
        }
        let episodes: Vec<Uuid> = shows.values().chain(seasons.values()).copied().collect();
        let parents = self.inner.catalog.work_parents(&episodes).await.map_err(failed)?;
        for (show, episode) in shows {
            if let Some((_, root)) = parents.get(&episode)
                && *root != episode
            {
                works.entry(show).or_insert(*root);
            }
        }
        for (season, episode) in seasons {
            if let Some((Some(parent), root)) = parents.get(&episode)
                && parent != root
            {
                works.entry(season).or_insert(*parent);
            }
        }
        Ok(Found { works, copies })
    }

    /// The works `items` are here, in their order, each once, those in
    /// `library` only (`None` for any library); and how many weren't found.
    async fn works_of(
        &self,
        found: &Found,
        items: &[Item],
        library: Option<Uuid>,
        once: bool,
    ) -> Result<(Vec<Uuid>, u64), JobError> {
        let mut works = Vec::with_capacity(items.len());
        let mut not_found = 0;
        // A collection here holds no seasons: those are counted apart.
        let items = items.iter().filter(|i| library.is_none() || i.kind != "season");
        for item in items {
            match found.work(&item.rating_key) {
                Some(work) => works.push(work),
                None => not_found += 1,
            }
        }
        if let Some(library) = library {
            let there = self.inner.catalog.works_in_library(library, &works).await.map_err(failed)?;
            let before = works.len();
            works.retain(|w| there.contains(w));
            not_found += (before - works.len()) as u64;
        }
        if once {
            let mut seen = HashSet::new();
            works.retain(|w| seen.insert(*w));
        }
        Ok((works, not_found))
    }

    /// The poster and background chosen or uploaded for a collection on
    /// Plex (locked there), brought to collection `id`: shown unless
    /// another was chosen here since. One Plex won't give is counted.
    async fn bring_collection_art(
        &self,
        run: &mut Run,
        server: &PlexServer,
        token: &Secret,
        item: &Item,
        id: Uuid,
    ) -> Result<(), Halt> {
        let locked = locked(item);
        let poster = item.thumb.as_ref().filter(|_| locked.contains("thumb"));
        let backdrop = item.art.as_ref().filter(|_| locked.contains("art"));
        let chosen = [poster, backdrop];
        let mut pictures = [None, None];
        for (picture, path) in pictures.iter_mut().zip(chosen) {
            let Some(path) = path else { continue };
            *picture = self.picture(server, token, path).await?;
            if picture.is_none() {
                run.progress.care.artwork.unreadable += 1;
            }
        }
        let [poster, backdrop] = pictures;
        let as_picture = |kind: &str, (hash, width, height): Picture| catalog::Picture {
            kind: kind.to_owned(),
            hash,
            width: width.map(i64::from),
            height: height.map(i64::from),
            tone: None,
        };
        let poster = poster.map(|p| as_picture("poster", p));
        let backdrop = backdrop.map(|p| as_picture("backdrop", p));
        self.write(run, self.inner.catalog.bring_collection_art(id, poster.as_ref(), backdrop.as_ref())).await??;
        Ok(())
    }

    /// Reads a picture of Plex's at `path` into the blob store, checked as
    /// a picture: none when Plex doesn't give it, it isn't one, or there's
    /// no blob store.
    async fn picture(&self, server: &PlexServer, token: &Secret, path: &str) -> Result<Option<Picture>, Halt> {
        let Some(blobs) = self.inner.blobs.get() else { return Ok(None) };
        let Some(bytes) = plex_ok(server.picture(token, path).await, true)? else { return Ok(None) };
        let ok = matches!(
            image::guess_format(&bytes),
            Ok(image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP | image::ImageFormat::Gif)
        );
        if !ok {
            return Ok(None);
        }
        // Its header read off the async threads, within bounds.
        let (bytes, seen) = tokio::task::spawn_blocking(move || {
            let seen = metadata::resize::seen(&bytes);
            (bytes, seen)
        })
        .await
        .map_err(failed)?;
        let hash = blobs.put(bytes).await.map_err(failed)?;
        Ok(Some((hash, seen.map(|(_, width, _)| width), seen.map(|(_, _, height)| height))))
    }

    /// The names of a library's tags a filter names, by field and Plex's
    /// id, read once for each field.
    async fn tags_for(
        &self,
        server: &PlexServer,
        token: &Secret,
        section: &str,
        filter: &filters::Filter,
        cache: &mut HashMap<(String, String), HashMap<String, String>>,
    ) -> Result<Tags, Halt> {
        let kind = filter.kind.unwrap_or(1);
        let section = filter.section.clone().unwrap_or_else(|| section.to_owned());
        let mut tags = Tags::new();
        for field in filter.tag_fields() {
            let key = (section.clone(), format!("{field}:{kind}"));
            if !cache.contains_key(&key) {
                let listed = plex_ok(server.tags(token, &section, &field, kind).await, true)?.unwrap_or_default();
                cache.insert(key.clone(), listed.into_iter().map(|t| (t.key, plex::trimmed(&t.title))).collect());
            }
            if let Some(names) = cache.get(&key) {
                tags.insert(field, names.clone());
            }
        }
        Ok(tags)
    }

    /// A library's collections here, by their titles alike
    /// ([`catalog::alike`]): their ids, for a filter's `collection` conditions.
    async fn collections_by_title(&self, library: Uuid) -> Result<Collections, JobError> {
        let here = self.inner.catalog.library_collections(library).await.map_err(failed)?;
        Ok(here.into_iter().map(|c| (catalog::alike(&c.title), c.id.simple().to_string())).collect())
    }

    // collections ---------------------------------------------------------------

    /// Each brought library's collections.
    pub(crate) async fn collections(&self, run: &mut Run, job: &JobCx) -> Result<Step, JobError> {
        let (server, token) = match self.server_for(run).await? {
            Reached::Server(reached) => *reached,
            Reached::NeedsSignIn => return Ok(sign_in()),
            Reached::Unreachable => return Ok(plex_down()),
        };
        let found = self.found_map(run).await?;
        for here in sections(run) {
            let done = format!("collections:{}", here.section);
            if run.progress.care.done.contains(&done) {
                continue;
            }
            let mut before = run.progress.clone();
            // Collections here hold movies and shows.
            if here.kind == "movies" || here.kind == "shows" {
                let listed = halted!(run, before, plex_ok(server.collections(&token, &here.section).await, true));
                let mut listed = unread(run, "collections_unread", listed);
                listed.truncate(catalog::COLLECTIONS_AT_MOST);
                halted!(run, before, with_locks(run, &server, &token, &mut listed).await);
                let mut listed: Vec<&Item> = listed.iter().collect();
                // Ordinary ones first: a smart one may name them.
                listed.sort_by_key(|c| c.smart);
                let mut tags = HashMap::new();
                for plex_collection in listed {
                    let unreadable = run.progress.care.artwork.unreadable;
                    let outcome = halted!(
                        run,
                        before,
                        self.bring_collection(run, &server, &token, &found, &here, plex_collection, &mut tags).await
                    );
                    // Kept should a later one halt the library: this one is
                    // done, so its pictures aren't asked for again.
                    before.care.artwork.unreadable += run.progress.care.artwork.unreadable - unreadable;
                    if outcome.collection.is_some()
                        && let Some(l) = run.progress.libraries.iter_mut().find(|l| l.section == here.section)
                    {
                        l.collections += 1;
                    }
                    run.progress.care.collections.push(outcome);
                }
                halted!(run, before, self.promote(run, &server, &token, &here).await);
            }
            run.progress.care.done.push(done);
            self.save(run).await?;
            let going = self.tell(run, MoveStateName::Running).await?;
            if job.should_stop() || !going {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
        }
        let count = |how: BroughtAs| run.progress.care.collections.iter().filter(|c| c.how == how).count() as u64;
        let counts = [
            ("manual", count(BroughtAs::Manual)),
            ("smart", count(BroughtAs::Smart)),
            ("as_listed", count(BroughtAs::AsListed)),
            ("found_again", count(BroughtAs::FoundAgain)),
            ("not_made", count(BroughtAs::NotMade)),
            ("removed_here", count(BroughtAs::RemovedHere)),
            ("box_sets", count(BroughtAs::BoxSet)),
        ];
        for (name, n) in counts {
            brought(run, name, n);
        }
        Ok(Step::Next)
    }

    /// The collection made by an earlier move from Plex's `key` (or that
    /// it was removed here since), or one of `library`'s with its title.
    async fn collection_here(
        &self,
        run: &Run,
        library: Uuid,
        key: &str,
        title: &str,
    ) -> Result<Here<Collection>, Halt> {
        let catalog = &self.inner.catalog;
        if let Some(earlier) = self.inner.store.brought_thing(&run.server_id, "collection", key).await?
            && let Some(id) = earlier.target
        {
            match catalog.collection(id).await? {
                Some(collection) if collection.library == library => return Ok(Here::Found(collection)),
                Some(_) => {}
                // Removed here, unless with its library, and this is
                // another.
                None if Self::container_of(&earlier) == Some(library) => return Ok(Here::Removed),
                None => {}
            }
        }
        let here = catalog.library_collections(library).await?;
        let lower = catalog::alike(title);
        Ok(here.into_iter().find(|c| catalog::alike(&c.title) == lower).map_or(Here::None, Here::Found))
    }

    /// Adds `works` to a collection, those it lacks, in chunks: one gone
    /// since it was found is counted as not found, and the rest are added.
    /// Refused, it keeps what it got, `outcome.problem` saying why.
    async fn add_works(
        &self,
        run: &Run,
        collection: Uuid,
        works: &[Uuid],
        outcome: &mut CollectionBrought,
    ) -> Result<(), Halt> {
        for chunk in works.chunks(catalog::CHANGED_AT_MOST) {
            match self.write(run, self.inner.catalog.bring_to_collection(collection, chunk)).await? {
                Ok(gone) => {
                    let gone = gone.unwrap_or(0) as u64;
                    outcome.works = outcome.works.saturating_sub(gone);
                    outcome.not_found += gone;
                }
                Err(CatalogError::Invalid { why, .. }) => {
                    outcome.problem = Some(why.to_owned());
                    break;
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "what bringing a collection reads")]
    async fn bring_collection(
        &self,
        run: &mut Run,
        server: &PlexServer,
        token: &Secret,
        found: &Found,
        here: &Brought,
        item: &Item,
        tags: &mut HashMap<(String, String), HashMap<String, String>>,
    ) -> Result<CollectionBrought, Halt> {
        let catalog = &self.inner.catalog;
        let title: String = plex::trimmed(&item.title).chars().take(catalog::TITLE_AT_MOST).collect();
        let mut outcome = CollectionBrought {
            section: here.section.clone(),
            plex_key: item.rating_key.clone(),
            title: title.clone(),
            collection: None,
            how: BroughtAs::Manual,
            box_set: None,
            works: 0,
            not_found: 0,
            not_kept: Vec::new(),
            differs: None,
            by_a_tool: by_a_tool(item),
            made_smart: false,
            rows: Vec::new(),
            problem: None,
        };
        if title.is_empty() {
            outcome.how = BroughtAs::NotMade;
            outcome.problem = Some("catalog.collections.titleEmpty".to_owned());
            return Ok(outcome);
        }
        // What it holds on Plex now, in its order, as found here. Plex
        // refusing it leaves a new one unmade, not made empty, unless it's
        // smart and its rule alone makes it.
        let items = plex_ok(server.collection_items(token, &item.rating_key).await, true)?;
        let unread = items.is_none();
        let items = items.unwrap_or_default();
        let (works, not_found) = self.works_of(found, &items, Some(here.library), true).await?;
        let works: Vec<Uuid> = works.into_iter().take(catalog::COLLECTION_WORKS_AT_MOST).collect();
        outcome.works = works.len() as u64;
        outcome.not_found = not_found;
        let seasons = items.iter().filter(|i| i.kind == "season").count();
        if seasons > 0 {
            let what = if seasons == 1 { "1 season stays".to_owned() } else { format!("{seasons} seasons stay") };
            let words = format!("{what} behind: collections here hold movies, shows and episodes");
            outcome.not_kept.push(not_kept("season", "kind", &words));
        }
        // One of TMDB's film series: its box set stands for it, and nothing
        // of it comes (plex.md#plex-collections-that-are-box-sets). Never a
        // smart one or a tool's, nor one holding anything else.
        if !item.smart
            && !unread
            && !outcome.by_a_tool
            && not_found == 0
            && seasons == 0
            && let Some(set) = catalog.box_set_holding(&works).await?
        {
            outcome.how = BroughtAs::BoxSet;
            outcome.box_set = Some(set);
            return Ok(outcome);
        }
        // Made by this move before it halted: as it was, finished if it
        // wasn't.
        if let Some((mut made, done)) =
            self.made_by_this_move::<CollectionBrought>(run, "collection", &item.rating_key).await?
        {
            if done {
                return Ok(made);
            }
            let collection = match made.collection {
                Some(id) => catalog.collection(id).await?,
                // Halted as it was made: the one with its title, if it was.
                None => {
                    let lower = catalog::alike(&title);
                    catalog
                        .library_collections(here.library)
                        .await?
                        .into_iter()
                        .find(|c| catalog::alike(&c.title) == lower)
                }
            };
            // Halted before it was made smart in place: as if found again,
            // below, which makes it smart if it still may be.
            let unmade = made.made_smart && collection.as_ref().is_some_and(|c| c.kind == CollectionKind::Manual);
            if let Some(collection) = collection.filter(|_| !unmade) {
                if made.how == BroughtAs::Smart && collection.kind == CollectionKind::Manual {
                    made.how = BroughtAs::AsListed;
                }
                made.collection = Some(collection.id);
                // As found now: some may have gone since it halted.
                if !unread {
                    (made.works, made.not_found) = (outcome.works, outcome.not_found);
                }
                self.set_made(run, "collection", &item.rating_key, collection.id, here.library, &made, false).await?;
                // Finished as far as it can be without its titles when
                // Plex won't give them: a later move adds those it lacks.
                let works = (!unread).then_some(works.as_slice());
                return self.finish_collection(run, server, token, here, item, works, &collection, made).await;
            }
        }
        match self.collection_here(run, here.library, &item.rating_key, &title).await? {
            Here::Found(earlier) => {
                // Brought as Plex listed it by an earlier move, unchanged
                // here since, and its filter translates now: made smart in
                // place, keeping its id, its rows and its pins.
                let unedited = item.smart && self.unedited_as_listed(run, &item.rating_key, &earlier).await?;
                if unedited {
                    let mut smart = outcome.clone();
                    if let Some(rule) = self.collection_rule(server, token, here, item, tags, &mut smart).await? {
                        // Halted from here, the move finds it as being
                        // made smart and finishes it.
                        smart.collection = Some(earlier.id);
                        smart.how = BroughtAs::Smart;
                        smart.made_smart = true;
                        // Still unchanged as far as a later move can tell,
                        // should this one stop before changing it.
                        self.set_made_collection(
                            run,
                            &item.rating_key,
                            earlier.id,
                            here.library,
                            &smart,
                            false,
                            Some(earlier.updated),
                        )
                        .await?;
                        let change = CollectionChange {
                            rule: Some(Some(rule)),
                            sort: Some("custom".to_owned()),
                            ..CollectionChange::default()
                        };
                        // Not changed here while Plex was asked.
                        let now = catalog.collection(earlier.id).await?;
                        let same =
                            now.is_some_and(|c| c.updated == earlier.updated && c.kind == CollectionKind::Manual);
                        let changed = match same {
                            true => self.write(run, catalog.change_collection(earlier.id, change)).await?,
                            false => Ok(None),
                        };
                        match changed {
                            Ok(Some(made)) => {
                                let works = (!unread).then_some(works.as_slice());
                                return self
                                    .finish_collection(run, server, token, here, item, works, &made, smart)
                                    .await;
                            }
                            // Changed or removed meanwhile, or the rule
                            // refused (its kind for this library): found
                            // again as it is.
                            Ok(None) | Err(CatalogError::Rule(_)) => {}
                            Err(err) => return Err(err.into()),
                        }
                    }
                }
                // Found again: it gets the titles it lacks and Plex's
                // poster and background (shown where none was chosen here
                // since), and nothing else changes.
                outcome.collection = Some(earlier.id);
                outcome.how = BroughtAs::FoundAgain;
                self.bring_collection_art(run, server, token, item, earlier.id).await?;
                if unread {
                    outcome.problem = Some("plex_unreadable".to_owned());
                } else if earlier.kind == CollectionKind::Manual {
                    self.add_works(run, earlier.id, &works, &mut outcome).await?;
                }
                // Still as Plex listed it, and unchanged but for what this
                // move added: a later move may make it smart.
                let still = match unedited {
                    true => catalog.collection(earlier.id).await?.map(|c| c.updated),
                    false => None,
                };
                self.set_made_collection(run, &item.rating_key, earlier.id, here.library, &outcome, true, still)
                    .await?;
                return Ok(outcome);
            }
            Here::Removed => {
                outcome.how = BroughtAs::RemovedHere;
                return Ok(outcome);
            }
            Here::None => {}
        }
        if unread && !item.smart {
            outcome.how = BroughtAs::NotMade;
            outcome.problem = Some("plex_unreadable".to_owned());
            return Ok(outcome);
        }
        let mut rule = None;
        if item.smart {
            rule = self.collection_rule(server, token, here, item, tags, &mut outcome).await?;
            outcome.how = if rule.is_some() { BroughtAs::Smart } else { BroughtAs::AsListed };
            // As Plex lists it needs what it lists.
            if unread && rule.is_none() {
                outcome.how = BroughtAs::NotMade;
                outcome.problem = Some("plex_unreadable".to_owned());
                return Ok(outcome);
            }
        }
        let summary =
            item.summary.as_deref().map(|s| plex::trimmed_to(s, catalog::SUMMARY_AT_MOST)).filter(|s| !s.is_empty());
        let by_a_tool = outcome.by_a_tool;
        let new = |rule: Option<SmartRule>| NewCollection {
            library: here.library,
            title: title.clone(),
            summary: summary.clone(),
            // Added as it's finished, which leaves out only those gone.
            works: Vec::new(),
            rule,
            builtin: None,
            // A tool's: the tool's token takes it over at its first change
            // (plex.md#kometa), unnamed until then.
            kept_by: by_a_tool.then(|| (Uuid::nil(), String::new())),
        };
        self.set_making(run, "collection", &item.rating_key, here.library, &outcome).await?;
        let made = match self.write(run, catalog.add_collection(new(rule.clone()))).await? {
            Ok(made) => Ok(made),
            // The rule refused as a whole (its kind for this library): the
            // collection comes as Plex lists it, if Plex lists it.
            Err(CatalogError::Rule(problem)) if rule.is_some() => {
                // What the rule kept another way goes with it.
                outcome.not_kept.retain(|n| n.why != "order");
                outcome.not_kept.push(not_kept("rule", "value", &problem.to_string()));
                if unread {
                    outcome.how = BroughtAs::NotMade;
                    outcome.problem = Some("plex_unreadable".to_owned());
                    return Ok(outcome);
                }
                outcome.how = BroughtAs::AsListed;
                self.set_making(run, "collection", &item.rating_key, here.library, &outcome).await?;
                self.write(run, catalog.add_collection(new(None))).await?
            }
            Err(err) => Err(err),
        };
        let made = match made {
            Ok(made) => made,
            Err(CatalogError::Invalid { why, .. }) => {
                outcome.how = BroughtAs::NotMade;
                outcome.problem = Some(why.to_owned());
                return Ok(outcome);
            }
            Err(err) => return Err(err.into()),
        };
        outcome.collection = Some(made.id);
        self.set_made(run, "collection", &item.rating_key, made.id, here.library, &outcome, false).await?;
        let works = (!unread).then_some(works.as_slice());
        self.finish_collection(run, server, token, here, item, works, &made, outcome).await
    }

    /// A collection this move made, finished: its titles all added (those
    /// it holds already are skipped), its poster and background (after its
    /// titles, as Plex may be waited for), its order and sort title, and a
    /// smart one checked against what Plex lists. `works` is `None` when
    /// Plex wouldn't give its titles: a manual one then holds what it
    /// held, saying so, and a smart one isn't checked. Nor is one whose
    /// rule can't be read.
    #[expect(clippy::too_many_arguments, reason = "what finishing a collection reads")]
    async fn finish_collection(
        &self,
        run: &mut Run,
        server: &PlexServer,
        token: &Secret,
        here: &Brought,
        item: &Item,
        works: Option<&[Uuid]>,
        made: &Collection,
        mut outcome: CollectionBrought,
    ) -> Result<CollectionBrought, Halt> {
        let catalog = &self.inner.catalog;
        let manual = made.kind == CollectionKind::Manual;
        if manual {
            match works {
                Some(works) => self.add_works(run, made.id, works, &mut outcome).await?,
                None => outcome.problem = Some("plex_unreadable".to_owned()),
            }
        } else if let (Some(rule), Some(works)) = (&made.rule, works) {
            // Checked against what Plex lists, by the works found here.
            let at_most = catalog::COLLECTION_WORKS_AT_MOST as u32;
            let scope = RuleScope::Library(here.library);
            let seer = limits::Seer::new(self.inner.limits.clone(), std::sync::Arc::new(self.inner.accounts.clone()));
            let access = seer.effective(run.profile, false).await.map_err(failed)?.access;
            let listed = catalog.evaluate_rule(&access, run.profile, rule, scope, 0, at_most).await?;
            let ours: HashSet<Uuid> = listed.items.iter().map(|w| w.id).collect();
            let plex: HashSet<Uuid> = works.iter().copied().collect();
            let differs = Differs {
                only_here: ours.difference(&plex).count() as u64,
                only_on_plex: plex.difference(&ours).count() as u64,
            };
            outcome.differs = (differs != Differs::default()).then_some(differs);
        }
        self.bring_collection_art(run, server, token, item, made.id).await?;
        if manual {
            let sort = match item.collection_sort.as_deref() {
                Some("0") => Some("release"),
                Some("1") => Some("title"),
                _ => None,
            };
            if let Some(sort) = sort {
                let change = CollectionChange { sort: Some(sort.to_owned()), ..CollectionChange::default() };
                self.write(run, catalog.change_collection(made.id, change)).await??;
            }
        }
        let sort_title =
            item.title_sort.as_deref().map(plex::trimmed).filter(|s| !s.eq_ignore_ascii_case(&outcome.title));
        if let Some(sort_title) = &sort_title {
            self.write(run, catalog.set_collection_sort_title(made.id, sort_title)).await??;
        }
        // One made as Plex lists it: when it last changed, so a later move
        // can tell it's unchanged here and make it smart.
        let unedited = match outcome.how {
            BroughtAs::AsListed => catalog.collection(made.id).await?.map(|c| c.updated),
            _ => None,
        };
        self.set_made_collection(run, &item.rating_key, made.id, here.library, &outcome, true, unedited).await?;
        Ok(outcome)
    }

    /// A smart Plex collection's rule, where its filter translates; what
    /// of it isn't kept, or is kept another way, goes in `outcome`.
    async fn collection_rule(
        &self,
        server: &PlexServer,
        token: &Secret,
        here: &Brought,
        item: &Item,
        tags: &mut HashMap<(String, String), HashMap<String, String>>,
        outcome: &mut CollectionBrought,
    ) -> Result<Option<SmartRule>, Halt> {
        let Some(content) = item.content.as_deref() else {
            outcome.not_kept.push(not_kept("content", "value", "Plex didn't give the collection's filter"));
            return Ok(None);
        };
        let filter = filters::read(content);
        let names = self.tags_for(server, token, &here.section, &filter, tags).await?;
        let collections = self.collections_by_title(here.library).await?;
        match filters::translate(&filter, &names, &collections, Some(&here.kind)) {
            Ok(translated) => match SmartRule::parse(&translated.rule) {
                Ok(parsed) => {
                    outcome.not_kept.extend(translated.notes);
                    Ok(Some(parsed))
                }
                Err(problem) => {
                    outcome.not_kept.push(not_kept("rule", "value", &problem.to_string()));
                    Ok(None)
                }
            },
            Err(problems) => {
                outcome.not_kept.extend(problems);
                Ok(None)
            }
        }
    }

    /// Whether `collection` is one an earlier move made from Plex's `key`
    /// as Plex listed it, and unchanged here since: its title, summary,
    /// order and titles as that move left them.
    async fn unedited_as_listed(&self, run: &Run, key: &str, collection: &Collection) -> Result<bool, Halt> {
        // A tool's that the tool has taken over is the tool's.
        if collection.kind != CollectionKind::Manual || collection.kept_by.is_some_and(|t| !t.is_nil()) {
            return Ok(false);
        }
        let Some(earlier) = self.inner.store.brought_thing(&run.server_id, "collection", key).await? else {
            return Ok(false);
        };
        if earlier.target != Some(collection.id) {
            return Ok(false);
        }
        let Some(value) = earlier.value.and_then(|v| serde_json::from_str::<Value>(&v).ok()) else {
            return Ok(false);
        };
        // Kept since moves have said: when it last changed by a move, for
        // one still as Plex listed it.
        if let Some(unedited) = value.get("unedited") {
            return Ok(unedited.as_i64().is_some_and(|at| collection.updated <= at));
        }
        // Kept before: made as Plex listed it by that move, and changed
        // last as that move made it, within minutes of making it (a move
        // runs on for hours after its collections, and a change made
        // meanwhile is the owner's).
        if value["outcome"]["how"].as_str() != Some("as_listed") {
            return Ok(false);
        }
        let Some(made_by) = value["run"].as_str().and_then(|r| r.parse::<Uuid>().ok()) else { return Ok(false) };
        let Some(that) = self.inner.store.run(made_by).await? else { return Ok(false) };
        Ok(that.ended.is_some_and(|ended| {
            collection.created >= that.started
                && collection.updated <= ended
                && collection.updated - collection.created <= MADE_WITHIN_MS
        }))
    }

    /// [`Self::set_made`] for a collection, with when it last changed if
    /// it's still as Plex listed it (`unedited`).
    #[expect(clippy::too_many_arguments, reason = "what a record of it holds")]
    async fn set_made_collection(
        &self,
        run: &Run,
        key: &str,
        target: Uuid,
        library: Uuid,
        outcome: &CollectionBrought,
        done: bool,
        unedited: Option<i64>,
    ) -> Result<(), Halt> {
        let value = json!({
            "run": run.id.to_string(), "container": library.to_string(), "outcome": outcome, "done": done,
            "unedited": unedited,
        })
        .to_string();
        self.keep_brought(run, "collection", key, Some(target), Some(&value)).await
    }

    /// The collections made from a library's, on the rows Plex promoted
    /// them to: its library's home for Plex's library recommendations, and
    /// Home for Plex's home screens, after the rows there.
    async fn promote(&self, run: &mut Run, server: &PlexServer, token: &Secret, here: &Brought) -> Result<(), Halt> {
        let catalog = &self.inner.catalog;
        let made: HashMap<String, Uuid> = run
            .progress
            .care
            .collections
            .iter()
            .filter(|c| c.section == here.section)
            // Not one made smart in place: its rows are as they were here.
            .filter(|c| matches!(c.how, BroughtAs::Manual | BroughtAs::Smart | BroughtAs::AsListed) && !c.made_smart)
            .filter_map(|c| Some((c.plex_key.clone(), c.collection?)))
            .collect();
        if made.is_empty() {
            return Ok(());
        }
        let hubs = plex_ok(server.hubs(token, &here.section).await, true)?.unwrap_or_default();
        let (mut library, mut home) = (Vec::new(), Vec::new());
        for hub in &hubs {
            let Some(key) = hub.collection() else { continue };
            let Some(id) = made.get(key) else { continue };
            if hub.promoted_to_recommended {
                library.push((key.to_owned(), *id));
            }
            if hub.promoted_to_own_home || hub.promoted_to_shared_home {
                home.push((key.to_owned(), *id));
            }
        }
        for (place, promoted, name) in
            [(RowPlace::Library(here.library), library, "library"), (RowPlace::Home, home, "home")]
        {
            if promoted.is_empty() {
                continue;
            }
            let mut rows: Vec<Uuid> = catalog.row_collections(place).await?.iter().map(|c| c.id).collect();
            // Those this move made: on the row already when it's done again
            // after a halt.
            let mut on = Vec::new();
            let mut added = false;
            for (key, id) in promoted {
                if !rows.contains(&id) && rows.len() < catalog::ROWS_AT_MOST {
                    rows.push(id);
                    added = true;
                }
                if rows.contains(&id) {
                    on.push(key);
                }
            }
            if added && !self.write(run, catalog.set_rows(place, &rows)).await?? {
                // A row went away meanwhile: the rows stay as they were.
                continue;
            }
            for c in run.progress.care.collections.iter_mut().filter(|c| c.section == here.section) {
                if on.contains(&c.plex_key) {
                    c.rows.push(name.to_owned());
                }
            }
        }
        Ok(())
    }

    // playlists -----------------------------------------------------------------

    /// Each person's video playlists, read as them.
    pub(crate) async fn playlists(&self, run: &mut Run, job: &JobCx) -> Result<Step, JobError> {
        let (server, token) = match self.server_for(run).await? {
            Reached::Server(reached) => *reached,
            Reached::NeedsSignIn => return Ok(sign_in()),
            Reached::Unreachable => return Ok(plex_down()),
        };
        let found = self.found_map(run).await?;
        let people: Vec<(String, Uuid)> =
            run.progress.people.iter().filter_map(|p| Some((p.plex_user.clone(), p.profile?))).collect();
        let mut tags = HashMap::new();
        for (plex_user, profile) in people {
            let done = format!("playlists:{plex_user}");
            if run.progress.care.done.contains(&done) {
                continue;
            }
            let before = run.progress.clone();
            let Some(choice) = run.choices.people.iter().find(|p| p.plex_user == plex_user).cloned() else {
                continue;
            };
            let theirs = if choice.owner {
                Some(token.clone())
            } else {
                match self.person_token(run, &choice, &token).await {
                    Ok(theirs) => theirs,
                    Err(PlexError::Refused) => None,
                    Err(err) => {
                        tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
                        return Ok(plex_down());
                    }
                }
            };
            let listed = match &theirs {
                Some(theirs) => halted!(run, before, plex_ok(server.playlists(theirs).await, false)),
                None => None,
            };
            match (theirs, listed) {
                (Some(theirs), Some(listed)) => {
                    for item in listed.iter().filter(|p| p.playlist_type.as_deref().is_none_or(|t| t == "video")) {
                        let outcome = halted!(
                            run,
                            before,
                            self.bring_playlist(
                                run, &server, &token, &theirs, &found, &plex_user, profile, item, &mut tags
                            )
                            .await
                        );
                        if outcome.playlist.is_some()
                            && let Some(p) = run.progress.people.iter_mut().find(|p| p.plex_user == plex_user)
                        {
                            p.playlists += 1;
                        }
                        run.progress.care.playlists.push(outcome);
                    }
                }
                // Plex asks for their PIN, which a restart forgets, or
                // won't let theirs be read: the report says so.
                _ => {
                    if let Some(p) = run.progress.people.iter_mut().find(|p| p.plex_user == plex_user)
                        && !p.not_kept.iter().any(|n| n == "playlists_unread")
                    {
                        p.not_kept.push("playlists_unread".to_owned());
                    }
                }
            }
            run.progress.care.done.push(done);
            self.save(run).await?;
            let going = self.tell(run, MoveStateName::Running).await?;
            if job.should_stop() || !going {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
        }
        let count = |how: BroughtAs| run.progress.care.playlists.iter().filter(|c| c.how == how).count() as u64;
        let counts = [
            ("manual", count(BroughtAs::Manual)),
            ("smart", count(BroughtAs::Smart)),
            ("as_listed", count(BroughtAs::AsListed)),
            ("found_again", count(BroughtAs::FoundAgain)),
            ("not_made", count(BroughtAs::NotMade)),
            ("removed_here", count(BroughtAs::RemovedHere)),
        ];
        for (name, n) in counts {
            brought(run, name, n);
        }
        Ok(Step::Next)
    }

    #[expect(clippy::too_many_arguments, reason = "what bringing a playlist reads")]
    async fn bring_playlist(
        &self,
        run: &Run,
        server: &PlexServer,
        token: &Secret,
        theirs: &Secret,
        found: &Found,
        plex_user: &str,
        profile: Uuid,
        item: &Item,
        tags: &mut HashMap<(String, String), HashMap<String, String>>,
    ) -> Result<PlaylistBrought, Halt> {
        let catalog = &self.inner.catalog;
        let title: String = plex::trimmed(&item.title).chars().take(catalog::PLAYLIST_TITLE_AT_MOST).collect();
        let mut outcome = PlaylistBrought {
            plex_user: plex_user.to_owned(),
            plex_key: item.rating_key.clone(),
            title: title.clone(),
            playlist: None,
            how: BroughtAs::Manual,
            works: 0,
            not_found: 0,
            not_kept: Vec::new(),
            problem: None,
        };
        if title.is_empty() {
            outcome.how = BroughtAs::NotMade;
            outcome.problem = Some("catalog.playlists.titleEmpty".to_owned());
            return Ok(outcome);
        }
        let items = plex_ok(server.playlist_items(theirs, &item.rating_key).await, false)?.unwrap_or_default();
        let (works, not_found) = self.works_of(found, &items, None, false).await?;
        let mut works: Vec<Uuid> = works.into_iter().take(catalog::ENTRIES_AT_MOST).collect();
        // One found may have gone since (removed, or merged into another),
        // and would be refused with all the rest.
        let here = catalog.works_here(&works).await?;
        let gone = works.iter().filter(|w| !here.contains(w)).count();
        outcome.works = (works.len() - gone) as u64;
        outcome.not_found = not_found + gone as u64;
        let key = format!("{plex_user}:{}", item.rating_key);
        let everything = Access::everything();
        // Made by this move before it halted: as it was, finished if it
        // wasn't.
        if let Some((mut made, done)) = self.made_by_this_move::<PlaylistBrought>(run, "playlist", &key).await? {
            if done {
                return Ok(made);
            }
            let playlist = match made.playlist {
                Some(id) => catalog.playlist(profile, id).await?,
                // Halted as it was made: the one with its title, if it was.
                None => {
                    let lower = catalog::alike(&title);
                    catalog.playlists(profile).await?.into_iter().find(|p| catalog::alike(&p.title) == lower)
                }
            };
            if let Some(playlist) = playlist {
                let id = playlist.id;
                made.playlist = Some(id);
                // As found now, as for a collection, if Plex gives them.
                if !items.is_empty() {
                    (made.works, made.not_found) = (outcome.works, outcome.not_found);
                }
                // On from the entries added before the halt, repeats kept:
                // counted with those gone since, whose places still count.
                if !is_smart(&playlist) {
                    let held = catalog.playlist_entries(&everything, &playlist).await?.len();
                    let mut left = works.split_off(held.min(works.len()));
                    left.retain(|w| here.contains(w));
                    for chunk in left.chunks(catalog::ADDED_AT_MOST) {
                        self.write(run, catalog.add_to_playlist(&everything, profile, id, chunk, None)).await??;
                    }
                }
                self.set_made(run, "playlist", &key, id, profile, &made, true).await?;
                return Ok(made);
            }
        }
        works.retain(|w| here.contains(w));
        let mut earlier = None;
        if let Some(thing) = self.inner.store.brought_thing(&run.server_id, "playlist", &key).await?
            && let Some(id) = thing.target
        {
            earlier = catalog.playlist(profile, id).await?;
            // Removed here since (not moved to another profile, nor this
            // person's profile another now): it stays removed.
            if earlier.is_none()
                && catalog.playlist_owner(id).await?.is_none()
                && Self::container_of(&thing) == Some(profile)
            {
                outcome.how = BroughtAs::RemovedHere;
                return Ok(outcome);
            }
        }
        if earlier.is_none() {
            let lower = catalog::alike(&title);
            earlier = catalog.playlists(profile).await?.into_iter().find(|p| catalog::alike(&p.title) == lower);
        }
        if let Some(earlier) = earlier {
            outcome.playlist = Some(earlier.id);
            outcome.how = BroughtAs::FoundAgain;
            self.fill_playlist(run, profile, &earlier, &works).await?;
            self.set_made(run, "playlist", &key, earlier.id, profile, &outcome, true).await?;
            return Ok(outcome);
        }
        let mut rule = None;
        if item.smart {
            match item.content.as_deref() {
                Some(content) => {
                    let filter = filters::read(content);
                    rule = self.playlist_rule(run, server, token, &filter, &mut outcome, tags).await?;
                }
                None => outcome.not_kept.push(not_kept("content", "value", "Plex didn't give the playlist's filter")),
            }
            outcome.how = if rule.is_some() { BroughtAs::Smart } else { BroughtAs::AsListed };
        }
        let first: Vec<Uuid> =
            if rule.is_some() { Vec::new() } else { works.iter().take(catalog::ADDED_AT_MOST).copied().collect() };
        self.set_making(run, "playlist", &key, profile, &outcome).await?;
        let made = catalog.add_playlist(&everything, profile, &title, rule.as_ref(), &first);
        let made = match self.write(run, made).await? {
            Ok(made) => made,
            Err(CatalogError::Invalid { why, .. }) => {
                outcome.how = BroughtAs::NotMade;
                outcome.problem = Some(why.to_owned());
                return Ok(outcome);
            }
            Err(err) => return Err(err.into()),
        };
        outcome.playlist = Some(made.id);
        self.set_made(run, "playlist", &key, made.id, profile, &outcome, false).await?;
        if rule.is_none() {
            for chunk in works.chunks(catalog::ADDED_AT_MOST).skip(1) {
                self.write(run, catalog.add_to_playlist(&everything, profile, made.id, chunk, None)).await??;
            }
        }
        self.set_made(run, "playlist", &key, made.id, profile, &outcome, true).await?;
        Ok(outcome)
    }

    /// Adds to an ordinary playlist the titles of `works` it lacks, in
    /// their order; a smart one is left as it is.
    async fn fill_playlist(
        &self,
        run: &Run,
        profile: Uuid,
        playlist: &catalog::Playlist,
        works: &[Uuid],
    ) -> Result<(), Halt> {
        if is_smart(playlist) {
            return Ok(());
        }
        let catalog = &self.inner.catalog;
        let everything = Access::everything();
        let held: HashSet<Uuid> =
            catalog.playlist_entries(&everything, playlist).await?.into_iter().map(|e| e.work).collect();
        let mut seen = HashSet::new();
        let lacking: Vec<Uuid> = works.iter().copied().filter(|w| !held.contains(w) && seen.insert(*w)).collect();
        for chunk in lacking.chunks(catalog::ADDED_AT_MOST) {
            self.write(run, catalog.add_to_playlist(&everything, profile, playlist.id, chunk, None)).await??;
        }
        Ok(())
    }

    /// A smart playlist's rule, where its filter translates and lists no
    /// more than on Plex: a playlist's rule here looks in every library,
    /// so one whose library isn't the only one of its kind here would list
    /// more, and comes as Plex lists it.
    async fn playlist_rule(
        &self,
        run: &Run,
        server: &PlexServer,
        token: &Secret,
        filter: &filters::Filter,
        outcome: &mut PlaylistBrought,
        tags: &mut HashMap<(String, String), HashMap<String, String>>,
    ) -> Result<Option<SmartRule>, Halt> {
        let library = filter
            .section
            .as_ref()
            .and_then(|s| run.progress.libraries.iter().find(|l| l.section == *s))
            .and_then(|l| l.library);
        let Some(library) = library else {
            outcome.not_kept.push(not_kept(
                "library",
                "other_libraries",
                "The library Plex's filter lists wasn't brought",
            ));
            return Ok(None);
        };
        let here = self.libraries_here().await.map_err(failed)?;
        let kind = here.iter().find(|h| h.id == library).map(|h| h.kind.clone()).unwrap_or_default();
        if here.iter().any(|h| h.id != library && h.kind == kind) {
            outcome.not_kept.push(not_kept(
                "library",
                "other_libraries",
                "A playlist's filter here looks in every library, and another library holds the same kind",
            ));
            return Ok(None);
        }
        let section = filter.section.clone().unwrap_or_default();
        let names = self.tags_for(server, token, &section, filter, tags).await?;
        let collections = self.collections_by_title(library).await?;
        match filters::translate(filter, &names, &collections, Some(&kind)) {
            Ok(translated) => match SmartRule::parse(&translated.rule) {
                Ok(rule) => {
                    outcome.not_kept.extend(translated.notes);
                    Ok(Some(rule))
                }
                Err(problem) => {
                    outcome.not_kept.push(not_kept("rule", "value", &problem.to_string()));
                    Ok(None)
                }
            },
            Err(problems) => {
                outcome.not_kept = problems;
                Ok(None)
            }
        }
    }

    // edits ---------------------------------------------------------------------

    /// Share the locks, but finish every library's ratings and hidden
    /// labels before a slow or missing picture can hold up the move.
    pub(crate) async fn edits_and_artwork(
        &self,
        run: &mut Run,
        job: &JobCx,
        saved: &mut HashMap<String, Artwork>,
    ) -> Result<Step, JobError> {
        let edits = run.step == "edits";
        let fields = run.choices.bring.matches_and_edits;
        let artwork = fields && self.inner.blobs.get().is_some();
        if !edits && !artwork {
            return Ok(Step::Next);
        }
        let mut pending = sections(run);
        pending.retain(|here| !run.progress.care.done.contains(&format!("{}:{}", run.step, here.section)));
        if !pending.is_empty() {
            let (server, token) = match self.server_for(run).await? {
                Reached::Server(reached) => *reached,
                Reached::NeedsSignIn => return Ok(sign_in()),
                Reached::Unreachable => return Ok(plex_down()),
            };
            let mut found = None;
            for here in pending {
                let before = run.progress.clone();
                let told = RatingsTold::new(self, here.library);
                let mut edited = HashSet::new();
                let types: &[u8] = match here.kind.as_str() {
                    "movies" => &[1],
                    "shows" if edits => &[2, 3, 4],
                    "shows" => &[2, 3],
                    _ => &[],
                };
                let paths = if let Some(paths) = saved.remove(&here.section) {
                    paths
                } else {
                    let found = match &mut found {
                        Some(map) => map,
                        None => found.insert(self.found_map(run).await?),
                    };
                    let mut paths = Artwork::default();
                    let kinds = if fields { types } else { &[] };
                    for &kind in kinds {
                        let pictures = artwork && kind != 4;
                        let items = halted!(
                            run,
                            before,
                            plex_ok(all_items(&server, &token, &here.section, kind, None).await, true)
                        );
                        let mut all = items.is_some();
                        let items = items.unwrap_or_default();
                        for keys in found_keys(found, &items).chunks(plex::WHOLE_AT_ONCE) {
                            let (whole, given) = halted!(run, before, read_whole(&server, &token, keys).await);
                            all &= given;
                            for item in &whole {
                                let locks = locked(item);
                                if locks.is_empty() {
                                    continue;
                                }
                                let Some(work) = found.work(&item.rating_key) else { continue };
                                if edits && halted!(run, before, self.bring_edits(run, &told, work, item, &locks).await)
                                {
                                    edited.insert(work);
                                }
                                if pictures {
                                    paths.remember(work, item, &locks);
                                }
                            }
                            if job.should_stop() || self.stopped(run).await? {
                                run.progress = before;
                                return Ok(Step::Wait(Duration::ZERO, None));
                            }
                        }
                        if !all {
                            paths.unread |= pictures;
                            if edits {
                                note_unread(run, "edits_unread");
                            }
                        }
                    }
                    if edits && let Some(&top) = types.first() {
                        edited.extend(halted!(
                            run,
                            before,
                            self.bring_labels(run, &told, &server, &token, found, &here.section, top).await
                        ));
                    }
                    paths
                };
                if edits && artwork {
                    saved.insert(here.section.clone(), paths);
                } else if !edits {
                    if paths.unread {
                        note_unread(run, "artwork_unread");
                    }
                    run.progress.care.artwork.overlays_left += paths.overlays;
                    for batch in paths.pictures.chunks(plex::WHOLE_AT_ONCE) {
                        for (work, kind, path) in batch {
                            match halted!(
                                run,
                                before,
                                self.bring_picture(run, &server, &token, *work, kind, path).await
                            ) {
                                PictureBrought::Brought => run.progress.care.artwork.pictures += 1,
                                PictureBrought::Same => {}
                                PictureBrought::KeptHere => run.progress.care.artwork.kept_here += 1,
                                PictureBrought::Unreadable => run.progress.care.artwork.unreadable += 1,
                            }
                        }
                        if job.should_stop() || self.stopped(run).await? {
                            run.progress = before;
                            return Ok(Step::Wait(Duration::ZERO, None));
                        }
                    }
                }
                if let Some(l) = run.progress.libraries.iter_mut().find(|l| l.section == here.section) {
                    l.edited += edited.len() as u64;
                    l.pictures += run.progress.care.artwork.pictures - before.care.artwork.pictures;
                }
                run.progress.care.done.push(format!("{}:{}", run.step, here.section));
                self.save(run).await?;
                let going = self.tell(run, MoveStateName::Running).await?;
                if job.should_stop() || !going {
                    return Ok(Step::Wait(Duration::ZERO, None));
                }
            }
        }
        if edits {
            let counts = &run.progress.care.edits;
            let (works, fields, labeled) = (counts.works, counts.fields, counts.labeled);
            brought(run, "works", works);
            brought(run, "fields", fields);
            brought(run, "labeled", labeled);
        } else {
            brought(run, "pictures", run.progress.care.artwork.pictures);
        }
        Ok(Step::Next)
    }

    /// One item's locked fields on its work, as the owner's: whether any
    /// were brought. `item` is read whole (its locks, every genre). A field
    /// the owner changed here since an earlier move brought it stays.
    async fn bring_edits(
        &self,
        run: &mut Run,
        told: &RatingsTold<'_>,
        work: Uuid,
        item: &Item,
        locked: &HashSet<&str>,
    ) -> Result<bool, Halt> {
        let catalog = &self.inner.catalog;
        let text = |v: &Option<String>, at_most: usize| -> Value {
            v.as_deref()
                .map(|s| plex::trimmed_to(s, at_most))
                .filter(|s| !s.is_empty())
                .map_or(Value::Null, Value::from)
        };
        let mut wanted: Vec<(&'static str, Value)> = Vec::new();
        for field in locked {
            let value = match *field {
                "title" => ("title", text(&Some(item.title.clone()), 500)),
                "titleSort" => ("sort_title", text(&item.title_sort, 500)),
                "originalTitle" => ("original_title", text(&item.original_title, 500)),
                "summary" => ("summary", text(&item.summary, 10_000)),
                "tagline" => ("tagline", text(&item.tagline, 500)),
                "originallyAvailableAt" => {
                    let day = item.originally_available_at.as_deref().map(|d| d.chars().take(10).collect::<String>());
                    ("date", day.map_or(Value::Null, Value::from))
                }
                "contentRating" => {
                    // Plex's `gb/15` is the rating `15`; a board's own
                    // slash (`in/U/A 13+`, `pt/M/12`) stays.
                    let rating = item.content_rating.as_deref().map(|r| without_country(r).to_owned());
                    ("content_rating", text(&rating, 16))
                }
                "genre" => {
                    let list: Vec<Value> = item
                        .genres
                        .iter()
                        .map(|g| plex::trimmed(&g.tag))
                        .filter(|g| !g.is_empty())
                        .take(32)
                        .map(Value::from)
                        .collect();
                    ("genres", Value::Array(list))
                }
                "studio" => {
                    *run.progress.care.edits.not_kept.entry("studio".to_owned()).or_default() += 1;
                    continue;
                }
                "year" if !locked.contains("originallyAvailableAt") => {
                    *run.progress.care.edits.not_kept.entry("year".to_owned()).or_default() += 1;
                    continue;
                }
                _ => continue,
            };
            // A title is never emptied.
            if value.0 == "title" && value.1.is_null() {
                continue;
            }
            wanted.push(value);
        }
        if wanted.is_empty() {
            return Ok(false);
        }
        wanted.sort_by_key(|(f, _)| *f);
        let Some(fields) = catalog.work_fields(work).await? else { return Ok(false) };
        let this_run = run.id.to_string();
        let mut any = false;
        for (field, value) in wanted {
            let Some(current) = fields.iter().find(|f| f.field == field) else { continue };
            let key = format!("{work}:{field}");
            // What a move brought before, and whether this one did.
            let earlier: Option<Value> = self
                .inner
                .store
                .brought_thing(&run.server_id, "edit", &key)
                .await?
                .and_then(|e| e.value)
                .and_then(|v| serde_json::from_str(&v).ok());
            let by_this_move = earlier.as_ref().is_some_and(|e| e["run"].as_str() == Some(&this_run));
            let text = json!({ "run": this_run, "value": value }).to_string();
            // A rating Plex gives with its country (`gb/15`) is read by that
            // country's table.
            let country = match field {
                "content_rating" => item.content_rating.as_deref().and_then(plex_rating_country),
                _ => None,
            };
            if current.source == "owner" {
                if current.value == value {
                    // Its country too, should it have been missed.
                    if let Some(country) = country
                        && self.write(run, catalog.set_rating_country(work, country)).await??
                    {
                        told.writing(work);
                    }
                    if by_this_move {
                        run.progress.care.edits.fields += 1;
                        any = true;
                    } else if earlier.as_ref().map(|e| &e["value"]) != Some(&value) {
                        // The same as Plex's: kept as brought, so a change
                        // on Plex comes next time.
                        let same = json!({ "value": value }).to_string();
                        self.keep_brought(run, "edit", &key, Some(work), Some(&same)).await?;
                    }
                    continue;
                }
                // Edited here since the move brought it, or before: it stays.
                if earlier.as_ref().map(|e| &e["value"]) != Some(&current.value) {
                    run.progress.care.edits.kept_here += 1;
                    continue;
                }
            } else if earlier.is_some() {
                // Taken back here since the move brought it: it stays so.
                run.progress.care.edits.kept_here += 1;
                continue;
            }
            // As one: a field here with no record would read as edited here.
            let edited = async {
                let mut tx = self.inner.store.db().write().await?;
                if !catalog.bring_edit(&mut tx, work, field, value.clone(), country).await? {
                    return Ok(false);
                }
                store::Store::set_brought_in(&mut tx, &run.server_id, "edit", &key, Some(work), Some(&text)).await?;
                tx.commit().await?;
                told.writing(work);
                Ok::<_, CatalogError>(true)
            };
            match self.write(run, edited).await? {
                Ok(true) => {
                    run.progress.care.edits.fields += 1;
                    any = true;
                }
                Ok(false) => return Ok(false),
                Err(CatalogError::Invalid { .. }) => {
                    *run.progress.care.edits.not_kept.entry(field.to_owned()).or_default() += 1;
                }
                Err(err) => return Err(err.into()),
            }
        }
        if any {
            run.progress.care.edits.works += 1;
        }
        Ok(any)
    }

    /// A library's labels on its works (a show's on the show), each label
    /// read by Plex's filter for it: only added, never taken off, and those
    /// hiding titles from someone brought first where there are too many. A
    /// tool's overlay label stays behind.
    #[expect(clippy::too_many_arguments, reason = "the library's place on Plex and here")]
    async fn bring_labels(
        &self,
        run: &mut Run,
        told: &RatingsTold<'_>,
        server: &PlexServer,
        token: &Secret,
        found: &Found,
        section: &str,
        kind: u8,
    ) -> Result<Vec<Uuid>, Halt> {
        let catalog = &self.inner.catalog;
        let tags = plex_ok(server.tags(token, section, "label", kind).await, true)?;
        let tags = unread(run, "labels_unread", tags);
        let mut labels: HashMap<Uuid, Vec<String>> = HashMap::new();
        for tag in tags {
            let name = plex::trimmed(&tag.title);
            if name.is_empty()
                || name.eq_ignore_ascii_case(OVERLAY_LABEL)
                || catalog::clean_labels(std::slice::from_ref(&name)).is_err()
            {
                continue;
            }
            let filter = format!("label={}", plex::encode(&tag.key));
            let items = plex_ok(all_items(server, token, section, kind, Some(&filter)).await, true)?;
            for item in unread(run, "labels_unread", items) {
                if let Some(work) = found.work(&item.rating_key) {
                    labels.entry(work).or_default().push(name.clone());
                }
            }
        }
        let this_run = run.id.to_string();
        // By the limits their profiles have here, an earlier move's too.
        let mut hiding: HashSet<String> = HashSet::new();
        for person in &run.choices.people {
            if let Some((_, profile)) = self.inner.store.person(&run.server_id, &person.plex_user).await?
                && let Some(limits) = self.inner.limits.get(profile).await.map_err(failed)?
            {
                hiding.extend(limits.hidden.iter().map(|l| l.to_ascii_lowercase()));
            }
        }
        let mut labeled = Vec::new();
        for (work, new) in labels {
            let mut all = catalog.work_labels(work).await?;
            let before = all.len();
            for label in new {
                if !all.iter().any(|l| l.eq_ignore_ascii_case(&label)) {
                    all.push(label);
                }
            }
            let room = catalog::LABELS_AT_MOST.max(before);
            if all.len() > room {
                all[before..].sort_by_key(|l| !hiding.contains(&l.to_ascii_lowercase()));
                all.truncate(room);
                *run.progress.care.edits.not_kept.entry("labels".to_owned()).or_default() += 1;
            }
            let key = work.to_string();
            if all.len() == before {
                // Labeled by this move before it halted: counted again.
                let earlier = self.inner.store.brought_thing(&run.server_id, "labels", &key).await?;
                if earlier.and_then(|e| e.value).as_deref() == Some(this_run.as_str()) {
                    labeled.push(work);
                }
                continue;
            }
            // Before the labels, so that halted between the two, the work
            // is still counted: only one with every label is looked up.
            self.keep_brought(run, "labels", &key, Some(work), Some(&this_run)).await?;
            match self.write(run, catalog.set_work_labels(work, &all)).await? {
                Ok(Some(_)) => {
                    told.writing(work);
                    labeled.push(work);
                }
                Ok(None) => {}
                Err(CatalogError::Invalid { .. }) => {
                    *run.progress.care.edits.not_kept.entry("labels".to_owned()).or_default() += 1;
                }
                Err(err) => return Err(err.into()),
            }
        }
        run.progress.care.edits.labeled += labeled.len() as u64;
        Ok(labeled)
    }

    // artwork -------------------------------------------------------------------

    /// One picture of Plex's as `work`'s own of `kind`, unless one was
    /// chosen (or the choice cleared) here since an earlier move brought
    /// it. Plex's address for a picture changes with it, so one brought
    /// before isn't read again.
    async fn bring_picture(
        &self,
        run: &Run,
        server: &PlexServer,
        token: &Secret,
        work: Uuid,
        kind: &str,
        path: &str,
    ) -> Result<PictureBrought, Halt> {
        let catalog = &self.inner.catalog;
        let key = format!("{work}:{kind}");
        // The owner's choice, if any (its hash, once fetched).
        let current = catalog.owner_picture(work, kind).await?;
        let earlier = self.inner.store.brought_thing(&run.server_id, "picture", &key).await?.and_then(|e| e.value);
        let earlier: Option<Value> = earlier.and_then(|v| serde_json::from_str(&v).ok());
        let earlier_hash = earlier.as_ref().and_then(|e| e["hash"].as_str()).map(str::to_owned);
        let earlier_path = earlier.as_ref().and_then(|e| e["path"].as_str()).map(str::to_owned);
        let this_run = run.id.to_string();
        let by_this_move = earlier.as_ref().is_some_and(|e| e["run"].as_str() == Some(&this_run));
        match (&current, &earlier_hash) {
            (Some(current), Some(hash)) if current.as_deref() != Some(hash.as_str()) => {
                return Ok(PictureBrought::KeptHere);
            }
            (Some(_), None) | (None, Some(_)) => return Ok(PictureBrought::KeptHere),
            (Some(_), Some(_)) if earlier_path.as_deref() == Some(path) => {
                return Ok(if by_this_move { PictureBrought::Brought } else { PictureBrought::Same });
            }
            _ => {}
        }
        let current = current.flatten();
        let Some((hash, width, height)) = self.picture(server, token, path).await? else {
            return Ok(PictureBrought::Unreadable);
        };
        let value = json!({ "hash": hash, "path": path, "run": this_run }).to_string();
        if current.as_deref() == Some(hash.as_str()) {
            let same = json!({ "hash": hash, "path": path }).to_string();
            self.keep_brought(run, "picture", &key, Some(work), Some(&same)).await?;
            return Ok(PictureBrought::Same);
        }
        // As one: a picture here with no record would read as chosen here.
        let kept = async {
            let mut tx = self.inner.store.db().write().await?;
            if !catalog.bring_picture(&mut tx, work, kind, &hash, width, height).await? {
                return Ok(false);
            }
            store::Store::set_brought_in(&mut tx, &run.server_id, "picture", &key, Some(work), Some(&value)).await?;
            tx.commit().await.map_err(failed)?;
            Ok::<_, Halt>(true)
        };
        if !self.write(run, kept).await?? {
            return Ok(PictureBrought::Unreadable);
        }
        self.inner.works_written.send(work);
        Ok(PictureBrought::Brought)
    }

    // markers -------------------------------------------------------------------

    /// Plex's intro and credits markers, on the copies they were found for,
    /// where a copy has none of its own.
    pub(crate) async fn markers(&self, run: &mut Run, job: &JobCx) -> Result<Step, JobError> {
        let (server, token) = match self.server_for(run).await? {
            Reached::Server(reached) => *reached,
            Reached::NeedsSignIn => return Ok(sign_in()),
            Reached::Unreachable => return Ok(plex_down()),
        };
        let found = self.found_map(run).await?;
        let mut previous = self.inner.store.written(run.id).await.map_err(failed)?;
        // Two Plex libraries may have the same title: counted once.
        let mut dated: HashSet<(Uuid, Uuid)> = HashSet::new();
        let mut marked: HashSet<Uuid> = HashSet::new();
        for here in sections(run) {
            let done = format!("markers:{}", here.section);
            let mut written = previous.remove(&here.section).unwrap_or_default();
            if run.progress.care.done.contains(&done) {
                dated.extend(written.dates.iter().map(|work| (here.library, *work)));
                marked.extend(&written.markers);
                continue;
            }
            let kind = match here.kind.as_str() {
                "movies" => Some(1),
                "shows" => Some(4),
                _ => None,
            };
            let before = run.progress.clone();
            if let Some(kind) = kind {
                let items = halted!(
                    run,
                    before,
                    plex_ok(all_items(&server, &token, &here.section, kind, Some("includeMarkers=1")).await, true)
                );
                let items = unread(run, "markers_unread", items);
                // Dates added, read with the markers: a work's moves
                // earlier, to when Plex had it.
                // Several of Plex's items may be one work: the earliest.
                let mut dates: HashMap<Uuid, (i64, &str)> = HashMap::new();
                for item in &items {
                    let Some(work) = found.work(&item.rating_key) else { continue };
                    let Some(at) = item.added_at.filter(|a| *a > 0).and_then(|a| a.checked_mul(1000)) else { continue };
                    let date = (at, item.rating_key.as_str());
                    dates.entry(work).and_modify(|d| *d = (*d).min(date)).or_insert(date);
                }
                let batch: Vec<_> = dates.iter().map(|(&work, &(at, _))| (work, at)).collect();
                for chunk in batch.chunks(500) {
                    let moved = async {
                        let mut tx = self.inner.store.db().write().await.map_err(failed)?;
                        let changed =
                            self.inner.catalog.bring_dates_added(&mut tx, here.library, chunk).await.map_err(failed)?;
                        if !changed.is_empty() {
                            let keys: Vec<_> = changed.iter().map(|work| dates[work].1).collect();
                            store::Store::record_dates(&mut tx, run.id, &keys).await.map_err(failed)?;
                        }
                        tx.commit().await.map_err(failed)?;
                        Ok::<_, JobError>(changed)
                    };
                    for work in self.write(run, moved).await?? {
                        self.inner.works_written.send(work);
                        written.dates.insert(work);
                    }
                    if job.should_stop() || self.stopped(run).await? {
                        run.progress = before;
                        return Ok(Step::Wait(Duration::ZERO, None));
                    }
                }
                let with_markers: Vec<(&Item, Uuid)> = (items.iter().filter(|i| !i.markers.is_empty()))
                    .filter_map(|i| Some((i, *found.copies.get(&i.rating_key)?)))
                    .collect();
                for chunk in with_markers.chunks(MARKED_AT_ONCE) {
                    let mut counts = run.progress.care.markers;
                    let marks = async {
                        let mut tx = self.inner.store.db().write().await.map_err(failed)?;
                        for &(item, copy) in chunk {
                            if written.markers.contains(&copy) {
                                continue;
                            }
                            let markers: Vec<(String, i64, i64)> = (item.markers.iter())
                                .map(|m| (m.kind.clone(), m.start_time_offset, m.end_time_offset))
                                .collect();
                            match catalog::Catalog::bring_markers(&mut tx, copy, &markers).await.map_err(failed)? {
                                Markers::Written => {
                                    store::Store::record_markers(&mut tx, run.id, &item.rating_key)
                                        .await
                                        .map_err(failed)?;
                                    written.markers.insert(copy);
                                }
                                Markers::HasOwn => counts.had_own += 1,
                                Markers::Parts => counts.parts += 1,
                                Markers::Nothing => {}
                            }
                        }
                        tx.commit().await.map_err(failed)
                    };
                    self.write(run, marks).await??;
                    run.progress.care.markers = counts;
                    if job.should_stop() || self.stopped(run).await? {
                        run.progress = before;
                        return Ok(Step::Wait(Duration::ZERO, None));
                    }
                }
                let new_dates = written.dates.iter().filter(|work| dated.insert((here.library, **work))).count();
                run.progress.care.dates_added += new_dates as u64;
                let new_copies = written.markers.iter().filter(|copy| marked.insert(**copy)).count();
                run.progress.care.markers.copies += new_copies as u64;
                if let Some(l) = run.progress.libraries.iter_mut().find(|l| l.section == here.section) {
                    l.markers += written.markers.len() as u64;
                }
            }
            run.progress.care.done.push(done);
            self.save(run).await?;
            let going = self.tell(run, MoveStateName::Running).await?;
            if job.should_stop() || !going {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
        }
        let copies = run.progress.care.markers.copies;
        brought(run, "copies", copies);
        let dates = run.progress.care.dates_added;
        brought(run, "dates_added", dates);
        Ok(Step::Next)
    }
}

/// The items Plex gave whole that were asked for by `keys`, each once.
fn asked(keys: &[&str], whole: Vec<Item>) -> Vec<Item> {
    let mut seen = HashSet::new();
    whole.into_iter().filter(|i| keys.contains(&i.rating_key.as_str()) && seen.insert(i.rating_key.clone())).collect()
}

/// The items `keys` names, read whole in one call, each once, and whether
/// Plex gave all of them. A batch Plex won't answer is read a key at a
/// time, so one item can't hold back the rest. A missing item is gone since
/// the listing. A busy server or a refused sign-in pauses the move even
/// during the individual reads.
async fn read_whole(server: &PlexServer, token: &Secret, keys: &[&str]) -> Result<(Vec<Item>, bool), Halt> {
    if let Some(whole) = plex_ok(server.metadata_of(token, keys).await, true)? {
        return Ok((asked(keys, whole), true));
    }
    let mut whole = Vec::new();
    let mut all = true;
    for key in keys {
        let answer = server.metadata_of(token, &[key]).await;
        if matches!(answer, Err(PlexError::NotFound)) {
            continue;
        }
        match plex_ok(answer, true)? {
            Some(read) => whole.extend(asked(&[key], read)),
            None => all = false,
        }
    }
    Ok((whole, all))
}

/// Gives a library's listed collections what Plex leaves out of listings
/// that bringing them reads: the fields it locks, and every label. Read
/// whole a batch at a time; those Plex won't give are brought as listed,
/// without their pictures, and that's said.
async fn with_locks(run: &mut Run, server: &PlexServer, token: &Secret, items: &mut [Item]) -> Result<(), Halt> {
    let keys: Vec<String> = items.iter().map(|i| i.rating_key.clone()).collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    for chunk in keys.chunks(plex::WHOLE_AT_ONCE) {
        let (whole, all) = read_whole(server, token, chunk).await?;
        if !all {
            note_unread(run, "collections_unread");
        }
        for read in whole {
            if let Some(item) = items.iter_mut().find(|i| i.rating_key == read.rating_key) {
                item.fields = read.fields;
                if !read.labels.is_empty() {
                    item.labels = read.labels;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plex_rating_names_its_country_before_a_slash() {
        assert_eq!(plex_rating_country("gb/15"), Some("gb"));
        assert_eq!(plex_rating_country("us/TV-MA"), Some("us"));
        assert_eq!(plex_rating_country("TV-MA"), None);
        assert_eq!(plex_rating_country("1/2"), None);
    }
}
