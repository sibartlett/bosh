//! A collection's cover and backdrop (catalog.md#a-collections-cover), and
//! the covers the server composes for collections, box sets and playlists.
//!
//! - **Chosen first**: a collection's chosen poster (uploaded, fetched from
//!   a link, brought from Plex, or one of its works' posters) is its
//!   picture; a work's is shown only to whoever may see that work.
//! - **Otherwise composed** from its cover works' posters, as the viewer
//!   sees them: each collection's cover works are picked once for its
//!   library (oldest collection first, those no collection before it
//!   shows, topped up with the rest), so a library's collections don't
//!   show the same posters where they can avoid it. A viewer's cover takes
//!   the picks it sees, in their order, then its own next.
//! - **Empty**: a collection the viewer sees no work of has no picture.
//! - **Its backdrop**: the chosen one (none, if so chosen), else its first
//!   work's the viewer sees, of its first eight, in its own order.
//!
//! - **A playlist's** is square, composed of its first works' posters
//!   ([`Catalog::playlist_covers`]): the web client draws the same itself.
//!
//! A composed cover is kept in `composed_covers` under its key (its shape,
//! the layout's version and its posters' hashes in order), with the posters
//! to make it from: derived, so never in a backup, and safe to clear.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError};

use futures_util::{StreamExt as _, TryStreamExt as _};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::artwork::{blob_of, hash_of};
use crate::collections::READ_AT_ONCE;
use crate::{Access, Catalog, CatalogError, Collection, Picture, PlaylistEntry, invalid, next_seq};

/// The composed cover's layout: a change to how covers are drawn bumps it,
/// so every cover is made again.
pub const COVER_LAYOUT: u32 = 1;
/// The same, of a playlist's square cover.
pub const SQUARE_LAYOUT: u32 = 1;
/// The most works a composed cover shows.
pub const COVER_WORKS: usize = 4;
/// A collection's cover works and backdrop come from its first works with
/// a poster (or a backdrop), this many.
pub const FIRST_WITH_PICTURES: usize = 8;
/// How many of a collection's first works are read for those.
const FIRST_READ: u32 = 16;
/// How long a library's picks are kept before they're made again (its
/// smart collections follow the library), unless one of its collections
/// changes first.
const PICKS_KEPT_MS: i64 = 60_000;

/// How a composed cover is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverShape {
    /// 2:3, as a poster: a collection's or a box set's.
    Poster,
    /// Square: a playlist's.
    Square,
}

impl CoverShape {
    /// As it's kept.
    fn code(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Square => "square",
        }
    }

    /// The key a cover composed of posters `hashes` (in order) is kept
    /// under: the shape, its layout's version and the hashes, hashed, as 64
    /// hex characters.
    pub fn key(self, hashes: &[String]) -> String {
        let layout = match self {
            Self::Poster => format!("cover:{COVER_LAYOUT}:"),
            Self::Square => format!("square:{SQUARE_LAYOUT}:"),
        };
        let mut hash = Sha256::new();
        hash.update(layout.as_bytes());
        for (n, poster) in hashes.iter().enumerate() {
            if n > 0 {
                hash.update(b",");
            }
            hash.update(poster.as_bytes());
        }
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// What was chosen for a collection's poster or backdrop.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ArtChoice {
    /// As the server makes it: the composed cover, or the first work's
    /// backdrop.
    #[default]
    Automatic,
    /// No backdrop.
    None,
    /// One of its works' pictures, as that work's is now.
    Work(Uuid),
    /// A picture of its own: `upload`, `link` or `plex`.
    Own { source: String, picture: Picture },
}

/// A collection's chosen artwork, and what a move from Plex brought.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CollectionArt {
    pub poster: ArtChoice,
    pub backdrop: ArtChoice,
    pub plex_poster: Option<Picture>,
    pub plex_backdrop: Option<Picture>,
}

/// A choice to make of a collection's poster or backdrop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtSet {
    Automatic,
    /// No backdrop: not a poster's choice.
    None,
    /// One of the works in its library.
    Work(Uuid),
    /// A picture in the blob store: `upload` or `link`.
    Own {
        source: &'static str,
        hash: String,
        width: Option<i64>,
        height: Option<i64>,
    },
    /// The one Plex brought.
    Plex,
}

/// A cover composed from posters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposedCover {
    pub shape: CoverShape,
    /// [`CoverShape::key`] of `posters`.
    pub key: String,
    /// The posters' hashes, in order: one to [`COVER_WORKS`].
    pub posters: Vec<String>,
}

impl ComposedCover {
    /// The cover made of `posters`, by their hashes.
    pub fn new(shape: CoverShape, posters: Vec<String>) -> Self {
        Self { shape, key: shape.key(&posters), posters }
    }
}
/// A collection's, a box set's or a playlist's poster or backdrop, as a
/// viewer sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cover {
    /// A picture of its own: chosen, brought, or a box set's from TMDB.
    Own(Picture),
    /// One of its works' pictures: chosen, or the first work's backdrop.
    Work(Uuid, Picture),
    /// Composed from its cover works' posters.
    Composed(ComposedCover),
}

impl Cover {
    /// The picture to serve, when it's one already made.
    pub fn picture(&self) -> Option<&Picture> {
        match self {
            Self::Own(picture) | Self::Work(_, picture) => Some(picture),
            Self::Composed(_) => None,
        }
    }

    /// What tells this picture apart from another: its hash, or a composed
    /// cover's key.
    pub fn tag(&self) -> &str {
        match self {
            Self::Own(picture) | Self::Work(_, picture) => &picture.hash,
            Self::Composed(composed) => &composed.key,
        }
    }
}

/// A collection as a viewer sees it: how many works it holds, its first
/// works, its cover and its backdrop.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CollectionLook {
    pub count: i64,
    /// Its first works the viewer sees, in its own order (up to 16).
    pub first: Vec<Uuid>,
    pub poster: Option<Cover>,
    pub backdrop: Option<Cover>,
}

impl CollectionLook {
    /// Its cover as shown (catalog.md#a-collections-cover): none composed
    /// when it holds nothing for the viewer, its own picture still.
    pub fn shown_poster(&self) -> Option<&Cover> {
        self.poster.as_ref().filter(|c| self.count > 0 || !matches!(c, Cover::Composed(_)))
    }
}

/// A library's collections' cover works, by collection, as everyone would
/// see them, and when they were picked.
#[derive(Debug)]
pub(crate) struct KeptPicks {
    at: i64,
    /// The library's collections: how many, and the latest change to one.
    mark: (i64, i64),
    picks: Arc<HashMap<Uuid, Vec<Uuid>>>,
}

pub(crate) type Picks = std::sync::Mutex<HashMap<Uuid, KeptPicks>>;

/// The picture a choice's JSON names, of `kind`.
fn picture_of(value: &Value, kind: &str) -> Option<Picture> {
    let hash = hash_of(value.get("blob")?.as_str()?)?;
    Some(Picture {
        kind: kind.to_owned(),
        hash: hash.to_owned(),
        width: value.get("width").and_then(Value::as_i64),
        height: value.get("height").and_then(Value::as_i64),
        tone: None,
    })
}

/// A choice as it's kept; automatic for one that can't be read.
fn choice_of(text: Option<&str>, kind: &str) -> ArtChoice {
    let Some(value) = text.and_then(|t| serde_json::from_str::<Value>(t).ok()) else {
        return ArtChoice::Automatic;
    };
    match value.get("source").and_then(Value::as_str) {
        Some("none") => ArtChoice::None,
        Some("work") => value
            .get("work")
            .and_then(Value::as_str)
            .and_then(|w| Uuid::try_parse(w).ok())
            .map_or(ArtChoice::Automatic, ArtChoice::Work),
        Some(source @ ("upload" | "link" | "plex")) => picture_of(&value, kind)
            .map_or(ArtChoice::Automatic, |picture| ArtChoice::Own { source: source.to_owned(), picture }),
        _ => ArtChoice::Automatic,
    }
}

/// A picture as a choice keeps it.
fn kept(source: &str, hash: &str, width: Option<i64>, height: Option<i64>) -> String {
    json!({"source": source, "blob": blob_of(hash), "width": width, "height": height}).to_string()
}

/// The works a viewer's automatic cover shows: of `picks` (as everyone
/// would see them), those in `first` (the viewer's first works), in their
/// order; then the rest of `first`; only works with a poster, at most
/// [`COVER_WORKS`].
pub(crate) fn cover_works(picks: &[Uuid], first: &[Uuid], has_poster: impl Fn(&Uuid) -> bool) -> Vec<Uuid> {
    let first: Vec<Uuid> = first.iter().filter(|w| has_poster(w)).take(FIRST_WITH_PICTURES).copied().collect();
    let mut works: Vec<Uuid> = picks.iter().filter(|w| first.contains(w)).take(COVER_WORKS).copied().collect();
    for work in &first {
        if works.len() >= COVER_WORKS {
            break;
        }
        if !works.contains(work) {
            works.push(*work);
        }
    }
    works
}

/// Each collection's cover works, from its first works with a poster
/// (`firsts`, oldest collection first): those no collection before it
/// shows, in order, topped up with the rest. One with a poster of its own
/// (`chosen_for`) gets what it would have without it, and shows none.
pub(crate) fn pick(firsts: &[(Uuid, Vec<Uuid>)], chosen_for: impl Fn(&Uuid) -> bool) -> HashMap<Uuid, Vec<Uuid>> {
    let mut used = HashSet::new();
    let mut picks = HashMap::with_capacity(firsts.len());
    for (collection, first) in firsts {
        let first: Vec<Uuid> = first.iter().take(FIRST_WITH_PICTURES).copied().collect();
        let mut chosen: Vec<Uuid> = first.iter().filter(|w| !used.contains(*w)).take(COVER_WORKS).copied().collect();
        for work in &first {
            if chosen.len() >= COVER_WORKS {
                break;
            }
            if !chosen.contains(work) {
                chosen.push(*work);
            }
        }
        if !chosen_for(collection) {
            used.extend(chosen.iter().copied());
        }
        picks.insert(*collection, chosen);
    }
    picks
}

/// The composed cover of `works`, from their `posters`; none without any.
pub(crate) fn composed(works: &[Uuid], posters: &HashMap<Uuid, Picture>) -> Option<Cover> {
    let hashes: Vec<String> = works.iter().filter_map(|w| posters.get(w).map(|p| p.hash.clone())).collect();
    if hashes.is_empty() {
        return None;
    }
    Some(Cover::Composed(ComposedCover::new(CoverShape::Poster, hashes)))
}

/// The works a playlist's cover is made from: the first [`COVER_WORKS`] of
/// its `entries`, each once.
pub fn first_works(entries: &[PlaylistEntry]) -> Vec<Uuid> {
    let mut firsts = Vec::with_capacity(COVER_WORKS);
    for entry in entries {
        if !firsts.contains(&entry.work) {
            firsts.push(entry.work);
        }
        if firsts.len() == COVER_WORKS {
            break;
        }
    }
    firsts
}

impl Catalog {
    /// Each of `collections`' chosen artwork, and what Plex brought.
    pub async fn collection_art(&self, collections: &[Uuid]) -> Result<HashMap<Uuid, CollectionArt>, CatalogError> {
        let ids = crate::ids_json(collections);
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", poster_choice, backdrop_choice, plex_poster, plex_backdrop FROM collections
               WHERE id IN (SELECT unhex(value) FROM json_each(?1))"#,
            ids
        )
        .fetch_all(self.db.read())
        .await?;
        let read = |text: Option<&str>, kind: &str| {
            text.and_then(|t| serde_json::from_str::<Value>(t).ok()).and_then(|v| picture_of(&v, kind))
        };
        Ok(rows
            .into_iter()
            .map(|r| {
                let art = CollectionArt {
                    poster: choice_of(r.poster_choice.as_deref(), "poster"),
                    backdrop: choice_of(r.backdrop_choice.as_deref(), "backdrop"),
                    plex_poster: read(r.plex_poster.as_deref(), "poster"),
                    plex_backdrop: read(r.plex_backdrop.as_deref(), "backdrop"),
                };
                (r.id, art)
            })
            .collect())
    }

    /// Chooses collection `id`'s poster and backdrop, those given: false
    /// when there's no such collection. A work chosen must be in its
    /// library, Plex's only where a move brought one, and none only a
    /// backdrop.
    pub async fn set_collection_art(
        &self,
        id: Uuid,
        poster: Option<ArtSet>,
        backdrop: Option<ArtSet>,
    ) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let Some(row) = sqlx::query!(
            r#"SELECT library_id AS "library!: Uuid", plex_poster, plex_backdrop FROM collections WHERE id = ?1"#,
            id
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(false);
        };
        for (kind, set, plex) in [("poster", poster, row.plex_poster), ("backdrop", backdrop, row.plex_backdrop)] {
            let Some(set) = set else { continue };
            let field = if kind == "poster" { "poster" } else { "backdrop" };
            let value = match set {
                // Kept as a choice: a move from Plex again leaves it.
                ArtSet::Automatic => Some(json!({"source": "automatic"}).to_string()),
                ArtSet::None if kind == "backdrop" => Some(json!({"source": "none"}).to_string()),
                ArtSet::None => return Err(invalid(field, "catalog.collections.noSuchArtwork")),
                ArtSet::Work(work) => {
                    let there = sqlx::query_scalar!(
                        r#"SELECT 1 AS "one!: i64" FROM library_works WHERE work_id = ?1 AND library_id = ?2"#,
                        work,
                        row.library
                    )
                    .fetch_optional(&mut *tx)
                    .await?;
                    if there.is_none() {
                        return Err(invalid(field, "catalog.collections.notInLibrary"));
                    }
                    Some(json!({"source": "work", "work": work.simple().to_string()}).to_string())
                }
                ArtSet::Own { source, hash, width, height } => Some(kept(source, &hash, width, height)),
                ArtSet::Plex => {
                    let picture = plex
                        .as_deref()
                        .and_then(|p| serde_json::from_str::<Value>(p).ok())
                        .and_then(|v| picture_of(&v, kind))
                        .ok_or_else(|| invalid(field, "catalog.collections.noSuchArtwork"))?;
                    Some(kept("plex", &picture.hash, picture.width, picture.height))
                }
            };
            if kind == "poster" {
                sqlx::query!("UPDATE collections SET poster_choice = ?2 WHERE id = ?1", id, value)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query!("UPDATE collections SET backdrop_choice = ?2 WHERE id = ?1", id, value)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        let seq = next_seq(&mut tx).await?;
        let now = self.context.now_ms();
        sqlx::query!("UPDATE collections SET seq = ?2, updated = ?3 WHERE id = ?1", id, seq, now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// The poster and backdrop a move from Plex brought for collection
    /// `id`: kept as Plex's, and shown unless another was chosen here
    /// since (moving in again fills them in). False when there's no such
    /// collection.
    pub async fn bring_collection_art(
        &self,
        id: Uuid,
        poster: Option<&Picture>,
        backdrop: Option<&Picture>,
    ) -> Result<bool, CatalogError> {
        if poster.is_none() && backdrop.is_none() {
            return Ok(true);
        }
        let poster = poster.map(|p| kept("plex", &p.hash, p.width, p.height));
        let backdrop = backdrop.map(|p| kept("plex", &p.hash, p.width, p.height));
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let changed = sqlx::query!(
            r#"UPDATE collections SET
                   plex_poster = coalesce(?2, plex_poster),
                   poster_choice = CASE WHEN ?2 IS NOT NULL AND (poster_choice IS NULL
                                         OR json_extract(poster_choice, '$.source') = 'plex')
                                        THEN ?2 ELSE poster_choice END,
                   plex_backdrop = coalesce(?3, plex_backdrop),
                   backdrop_choice = CASE WHEN ?3 IS NOT NULL AND (backdrop_choice IS NULL
                                           OR json_extract(backdrop_choice, '$.source') = 'plex')
                                          THEN ?3 ELSE backdrop_choice END,
                   seq = ?4
               WHERE id = ?1"#,
            id,
            poster,
            backdrop,
            seq
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(changed > 0)
    }

    /// The pictures collections keep of their own (uploaded, fetched from
    /// a link or brought from Plex): uploads, so in every backup.
    pub(crate) async fn collection_uploads(&self) -> Result<Vec<String>, CatalogError> {
        let blobs = sqlx::query_scalar!(
            r#"SELECT blob AS "blob!: String" FROM (
                   SELECT json_extract(poster_choice, '$.blob') AS blob FROM collections
                   WHERE json_extract(poster_choice, '$.source') IN ('upload', 'link', 'plex')
                   UNION SELECT json_extract(backdrop_choice, '$.blob') FROM collections
                   WHERE json_extract(backdrop_choice, '$.source') IN ('upload', 'link', 'plex')
                   UNION SELECT json_extract(plex_poster, '$.blob') FROM collections WHERE plex_poster IS NOT NULL
                   UNION SELECT json_extract(plex_backdrop, '$.blob') FROM collections WHERE plex_backdrop IS NOT NULL
               ) WHERE blob IS NOT NULL"#
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(blobs.iter().filter_map(|b| hash_of(b).map(str::to_owned)).collect())
    }

    /// Each of `library`'s collections' cover works, as everyone would see
    /// them: picked once for the library, kept a minute, and picked again
    /// at once when one of its collections changes.
    pub async fn cover_picks(&self, library: Uuid) -> Result<Arc<HashMap<Uuid, Vec<Uuid>>>, CatalogError> {
        let mark = sqlx::query!(
            r#"SELECT COUNT(*) AS "n!: i64", IFNULL(MAX(seq), 0) AS "seq!: i64" FROM collections WHERE library_id = ?1"#,
            library
        )
        .fetch_one(self.db.read())
        .await?;
        let mark = (mark.n, mark.seq);
        let now = self.context.now_ms();
        {
            let kept = self.cover_picks.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(kept) = kept.get(&library)
                && kept.mark == mark
                && (0..PICKS_KEPT_MS).contains(&(now - kept.at))
            {
                return Ok(kept.picks.clone());
            }
        }
        let mut collections = self.library_collections(library).await?;
        let ids: Vec<Uuid> = collections.iter().map(|c| c.id).collect();
        let art = self.collection_art(&ids).await?;
        collections.sort_by_key(|c| (c.created, c.id));
        let counts = self.collection_counts(&Access::everything(), Uuid::nil(), &collections, FIRST_READ).await?;
        let mut all: Vec<Uuid> = counts.values().flat_map(|(_, works)| works.iter().copied()).collect();
        all.sort_unstable();
        all.dedup();
        let posters = self.chosen_pictures(&all, "poster").await?;
        let firsts: Vec<(Uuid, Vec<Uuid>)> = collections
            .iter()
            .map(|c| {
                let first = counts.get(&c.id).map(|(_, works)| works.as_slice()).unwrap_or_default();
                (c.id, first.iter().filter(|w| posters.contains_key(w)).copied().collect())
            })
            .collect();
        let picks = Arc::new(pick(&firsts, |c| art.get(c).is_some_and(|a| a.poster != ArtChoice::Automatic)));
        let mut kept = self.cover_picks.lock().unwrap_or_else(PoisonError::into_inner);
        kept.insert(library, KeptPicks { at: now, mark, picks: picks.clone() });
        Ok(picks)
    }

    /// `collections` as a profile with `access` sees them: how many works
    /// each holds for it, its first works, its cover and its backdrop.
    pub async fn collection_looks(
        &self,
        access: &Access,
        profile: Uuid,
        collections: &[Collection],
    ) -> Result<HashMap<Uuid, CollectionLook>, CatalogError> {
        let counts = self.collection_counts(access, profile, collections, FIRST_READ).await?;
        self.looks_of(access, collections, &counts).await
    }

    /// Those of `collections` shown to `profile`, in the same order, each
    /// as it sees it: every one for an `admin`, else as
    /// [`Self::collection_shown`] says.
    pub async fn collections_shown(
        &self,
        access: &Access,
        profile: Uuid,
        mut collections: Vec<Collection>,
        admin: bool,
    ) -> Result<Vec<(Collection, CollectionLook)>, CatalogError> {
        let counts = if admin {
            self.collection_counts(access, profile, &collections, FIRST_READ).await?
        } else {
            self.shown_counts(access, profile, &collections, FIRST_READ).await?
        };
        collections.retain(|c| counts.contains_key(&c.id));
        let mut looks = self.looks_of(access, &collections, &counts).await?;
        Ok(collections.into_iter().filter_map(|c| looks.remove(&c.id).map(|look| (c, look))).collect())
    }

    /// Whether any of `collections`, all in libraries `access` sees, is
    /// shown to `profile`, not an administrator's, as
    /// [`Self::collections_shown`] lists them: without their covers, and
    /// stopping at one that is.
    pub async fn any_collection_shown(
        &self,
        access: &Access,
        profile: Uuid,
        collections: &[Collection],
    ) -> Result<bool, CatalogError> {
        let shown = |collection| async move {
            let counts = self.shown_counts(access, profile, std::slice::from_ref(collection), 1).await?;
            Ok::<_, CatalogError>(!counts.is_empty())
        };
        // Most often the first is. Past it, several are read at once.
        let Some((first, rest)) = collections.split_first() else { return Ok(false) };
        if shown(first).await? {
            return Ok(true);
        }
        let each: Vec<_> = rest.iter().map(shown).collect();
        let mut read = futures_util::stream::iter(each).buffer_unordered(READ_AT_ONCE);
        while let Some(shown) = read.try_next().await? {
            if shown {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `collections`' looks, from how many works each holds and its first
    /// ones.
    async fn looks_of(
        &self,
        access: &Access,
        collections: &[Collection],
        counts: &HashMap<Uuid, (i64, Vec<Uuid>)>,
    ) -> Result<HashMap<Uuid, CollectionLook>, CatalogError> {
        let ids: Vec<Uuid> = collections.iter().map(|c| c.id).collect();
        let art = self.collection_art(&ids).await?;
        // The works chosen, where the viewer sees them.
        let mut chosen: Vec<Uuid> = art
            .values()
            .flat_map(|a| [&a.poster, &a.backdrop])
            .filter_map(|c| if let ArtChoice::Work(w) = c { Some(*w) } else { None })
            .collect();
        chosen.sort_unstable();
        chosen.dedup();
        let mut seen = HashSet::new();
        for work in chosen {
            if self.sees(access, work).await? {
                seen.insert(work);
            }
        }
        let mut all: Vec<Uuid> = counts.values().flat_map(|(_, works)| works.iter().copied()).collect();
        all.extend(seen.iter().copied());
        all.sort_unstable();
        all.dedup();
        let posters = self.chosen_pictures(&all, "poster").await?;
        let backdrops = self.chosen_pictures(&all, "backdrop").await?;
        // Picked for those shown a composed cover: a chosen work's poster
        // the viewer doesn't see gives way to the automatic one.
        let mut picks = HashMap::new();
        for collection in collections {
            let composed = match art.get(&collection.id).map(|a| &a.poster) {
                Some(ArtChoice::Own { .. }) => false,
                Some(ArtChoice::Work(work)) => !(seen.contains(work) && posters.contains_key(work)),
                _ => true,
            };
            if composed && !picks.contains_key(&collection.library) {
                picks.insert(collection.library, self.cover_picks(collection.library).await?);
            }
        }
        let mut looks = HashMap::with_capacity(collections.len());
        for collection in collections {
            let (count, first) = counts.get(&collection.id).cloned().unwrap_or_default();
            let art = art.get(&collection.id).cloned().unwrap_or_default();
            let poster = match art.poster {
                ArtChoice::Own { picture, .. } => Some(Cover::Own(picture)),
                ArtChoice::Work(work) if seen.contains(&work) && posters.contains_key(&work) => {
                    posters.get(&work).map(|p| Cover::Work(work, p.clone()))
                }
                _ => {
                    let picked = picks.get(&collection.library).and_then(|p| p.get(&collection.id));
                    let works = cover_works(picked.map_or(&[][..], Vec::as_slice), &first, |w| posters.contains_key(w));
                    composed(&works, &posters)
                }
            };
            let backdrop = match art.backdrop {
                ArtChoice::None => None,
                ArtChoice::Own { picture, .. } => Some(Cover::Own(picture)),
                ArtChoice::Work(work) if seen.contains(&work) && backdrops.contains_key(&work) => {
                    backdrops.get(&work).map(|p| Cover::Work(work, p.clone()))
                }
                // The first of its first works with a backdrop, as Choose
                // artwork's Automatic shows it.
                _ => first.iter().find_map(|w| backdrops.get(w).map(|p| Cover::Work(*w, p.clone()))),
            };
            looks.insert(collection.id, CollectionLook { count, first, poster, backdrop });
        }
        Ok(looks)
    }

    /// `collection`'s automatic cover as a profile with `access` sees it,
    /// whatever was chosen: what Choose artwork's Automatic shows, and its
    /// cover once Automatic is saved.
    pub async fn automatic_cover(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
    ) -> Result<Option<ComposedCover>, CatalogError> {
        let counts = self.collection_counts(access, profile, std::slice::from_ref(collection), FIRST_READ).await?;
        let first = counts.get(&collection.id).map(|(_, works)| works.clone()).unwrap_or_default();
        let picks = self.cover_picks(collection.library).await?;
        let posters = self.chosen_pictures(&first, "poster").await?;
        let picked = picks.get(&collection.id).map_or(&[][..], Vec::as_slice);
        let works = cover_works(picked, &first, |w| posters.contains_key(w));
        Ok(match composed(&works, &posters) {
            Some(Cover::Composed(cover)) => Some(cover),
            _ => None,
        })
    }

    /// The covers of playlists (by id, each with its entries the viewer
    /// sees through `access`): the posters of its first works
    /// ([`first_works`]), an episode's being its show's. Four make a 2×2;
    /// with fewer, the first is the cover; without any there's none.
    pub async fn playlist_covers(
        &self,
        access: &Access,
        playlists: &[(Uuid, Vec<PlaylistEntry>)],
    ) -> Result<HashMap<Uuid, ComposedCover>, CatalogError> {
        let firsts: Vec<(Uuid, Vec<Uuid>)> =
            playlists.iter().map(|(id, entries)| (*id, first_works(entries))).collect();
        let works: Vec<Uuid> = firsts.iter().flat_map(|(_, works)| works).copied().collect();
        if works.is_empty() {
            return Ok(HashMap::new());
        }
        let shows = self.episode_places(access, &works).await?;
        let pictured = |work: &Uuid| shows.get(work).map_or(*work, |place| place.show);
        let posters = self.chosen_pictures(&works.iter().map(pictured).collect::<Vec<_>>(), "poster").await?;
        Ok(firsts
            .into_iter()
            .filter_map(|(id, works)| {
                let mut hashes: Vec<String> =
                    works.iter().filter_map(|w| Some(posters.get(&pictured(w))?.hash.clone())).collect();
                if hashes.len() < COVER_WORKS {
                    hashes.truncate(1);
                }
                (!hashes.is_empty()).then(|| (id, ComposedCover::new(CoverShape::Square, hashes)))
            })
            .collect())
    }

    /// The composed cover kept under `key`, and the picture made of it if
    /// it's been made.
    pub async fn composed_cover(&self, key: &str) -> Result<Option<(ComposedCover, Option<String>)>, CatalogError> {
        let row = sqlx::query!("SELECT shape, posters, blob FROM composed_covers WHERE key = ?1", key)
            .fetch_optional(self.db.read())
            .await?;
        Ok(row.map(|r| {
            let shape = if r.shape == CoverShape::Square.code() { CoverShape::Square } else { CoverShape::Poster };
            let posters: Vec<String> = serde_json::from_str(&r.posters).unwrap_or_default();
            let cover = ComposedCover { shape, key: key.to_owned(), posters };
            (cover, r.blob.as_deref().and_then(hash_of).map(str::to_owned))
        }))
    }

    /// Keeps `covers` (their keys and posters) to be made when they're
    /// first asked for: those not kept already, and marks each seen. Most
    /// listings write nothing: a cover's seen is kept to the day.
    pub async fn remember_covers(&self, covers: &[&ComposedCover]) -> Result<(), CatalogError> {
        if covers.is_empty() {
            return Ok(());
        }
        let now = self.context.now_ms();
        let since = now - DAY_MS;
        let keys = Value::Array(covers.iter().map(|c| Value::String(c.key.clone())).collect()).to_string();
        // Read first, written only when one is new or its seen is a day
        // old; written as an upsert, so one forgotten meanwhile comes back.
        let fresh = sqlx::query_scalar!(
            r#"SELECT count(*) AS "n!: i64" FROM composed_covers
               WHERE key IN (SELECT value FROM json_each(?1)) AND seen >= ?2"#,
            keys,
            since
        )
        .fetch_one(self.db.read())
        .await?;
        let distinct: HashSet<&str> = covers.iter().map(|c| c.key.as_str()).collect();
        if usize::try_from(fresh).unwrap_or(0) >= distinct.len() {
            return Ok(());
        }
        let mut tx = self.db.write().await?;
        for cover in covers {
            let posters = serde_json::to_string(&cover.posters).unwrap_or_else(|_| "[]".to_owned());
            let shape = cover.shape.code();
            sqlx::query!(
                "INSERT INTO composed_covers (key, shape, posters, seen) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (key) DO UPDATE SET seen = excluded.seen WHERE seen < ?5",
                cover.key,
                shape,
                posters,
                now,
                since
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Keeps the picture made for `cover` (`hash`, in the blob store), or
    /// that it can't be made (`None`): asked again then, the next time it's
    /// served.
    pub async fn cover_made(&self, cover: &ComposedCover, hash: Option<&str>) -> Result<(), CatalogError> {
        let shape = cover.shape.code();
        let posters = serde_json::to_string(&cover.posters).unwrap_or_else(|_| "[]".to_owned());
        let blob = hash.map(blob_of);
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO composed_covers (key, shape, posters, blob, seen) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (key) DO UPDATE SET blob = excluded.blob, seen = excluded.seen",
            cover.key,
            shape,
            posters,
            blob,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Forgets the covers no listing has named for 30 days (a collection's
    /// works or their posters changed since). Their pictures leave the blob
    /// store in a clear-up ([`Self::look_at_pictures`]).
    pub async fn forget_unseen_covers(&self) -> Result<(), CatalogError> {
        let before = self.context.now_ms() - FORGET_AFTER_MS;
        let mut tx = self.db.write().await?;
        sqlx::query!("DELETE FROM composed_covers WHERE seen < ?1", before).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// A day, in milliseconds: how stale a cover's seen may be.
pub(crate) const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long a cover no listing names is kept.
const FORGET_AFTER_MS: i64 = 30 * DAY_MS;

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: u128) -> Vec<Uuid> {
        (1..=n).map(Uuid::from_u128).collect()
    }

    #[test]
    fn collections_avoid_the_posters_those_before_them_show() {
        let works = ids(8);
        let firsts = vec![
            (Uuid::from_u128(100), works.clone()),
            (Uuid::from_u128(101), works.clone()),
            (Uuid::from_u128(102), works[..5].to_vec()),
        ];
        let picks = pick(&firsts, |_| false);
        assert_eq!(picks[&Uuid::from_u128(100)], works[..4]);
        assert_eq!(picks[&Uuid::from_u128(101)], works[4..8]);
        // Nothing new left for the third: its first five, the one no
        // collection showed... none: topped up in its order.
        assert_eq!(picks[&Uuid::from_u128(102)], works[..4]);
        let few = pick(&[(Uuid::from_u128(1), works[..2].to_vec())], |_| false);
        assert_eq!(few[&Uuid::from_u128(1)], works[..2]);
    }

    #[test]
    fn a_viewer_sees_the_picks_it_may_see_then_its_own() {
        let works = ids(10);
        let picks = vec![works[4], works[5], works[6], works[7]];
        // It sees works 0..6 only (works 6 and 7 hidden).
        let first: Vec<Uuid> = works[..6].to_vec();
        let shown = cover_works(&picks, &first, |_| true);
        assert_eq!(shown, vec![works[4], works[5], works[0], works[1]]);
        // A work without a poster is passed over.
        let shown = cover_works(&picks, &first, |w| *w != works[0]);
        assert_eq!(shown, vec![works[4], works[5], works[1], works[2]]);
        assert!(cover_works(&picks, &[], |_| true).is_empty());
    }

    #[test]
    fn a_choice_is_read_as_it_was_kept() {
        let hash = "a".repeat(64);
        let own = kept("upload", &hash, Some(10), Some(15));
        assert!(
            matches!(choice_of(Some(&own), "poster"), ArtChoice::Own { source, picture } if source == "upload" && picture.hash == hash)
        );
        let work = Uuid::from_u128(7);
        let text = json!({"source": "work", "work": work.simple().to_string()}).to_string();
        assert_eq!(choice_of(Some(&text), "poster"), ArtChoice::Work(work));
        assert_eq!(choice_of(Some(r#"{"source":"none"}"#), "backdrop"), ArtChoice::None);
        assert_eq!(choice_of(None, "poster"), ArtChoice::Automatic);
        assert_eq!(choice_of(Some("not json"), "poster"), ArtChoice::Automatic);
    }

    #[test]
    fn a_cover_key_follows_its_posters_and_their_order() {
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let (key, square) = (|h: &[String]| CoverShape::Poster.key(h), |h: &[String]| CoverShape::Square.key(h));
        assert_eq!(key(&[a.clone(), b.clone()]), key(&[a.clone(), b.clone()]));
        assert_ne!(key(&[a.clone(), b.clone()]), key(&[b, a.clone()]));
        assert_ne!(key(std::slice::from_ref(&a)), square(std::slice::from_ref(&a)));
        assert_eq!(square(&[a]).len(), 64);
    }
}
