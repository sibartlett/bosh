//! Box sets ([catalog.md](../../../specs/catalog.md#box-sets)): a film
//! series as its provider lists it (a TMDB movie's
//! `belongs_to_collection`), its own kind of thing, not a collection.
//! Nobody makes one: the server keeps one for each set its movies are in,
//! for the whole server, and reads its parts, name, summary and pictures
//! from the provider as its films are matched and refreshed.
//!
//! A box set has no access of its own: a profile sees it only through the
//! films it may see ([`Access`]), checked in the queries as for works
//! (catalog.md#who-sees-a-box-set). A film the profile may not see is to
//! it as one the server doesn't have, and one the server doesn't have is
//! shown only to a profile that sees the whole server; a set with no film
//! the profile may see isn't there for it. A hidden set is there for
//! administrators only, and never on a film's page.

use std::collections::HashMap;

use uuid::Uuid;

use crate::artwork::{Picture, blob_of, hash_of};
use crate::{Access, COVER_WORKS, Catalog, CatalogError, Cover, next_seq};

type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

/// The box set a work belongs to, as its provider says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSet {
    /// `tmdb`.
    pub provider: String,
    pub id: String,
    pub title: String,
}

/// A box set's name, in characters.
pub const BOX_SET_NAME_AT_MOST: usize = 200;
/// A box set's summary, in characters.
pub const BOX_SET_SUMMARY_AT_MOST: usize = 4000;
/// The parts kept of one box set.
pub const BOX_SET_PARTS_AT_MOST: usize = 200;
/// A box set listed in a library has at least this many of its films there.
pub const BOX_SET_LISTED_FROM: usize = 2;

/// What the provider says of a box set, to write.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BoxSetInfo {
    pub name: String,
    pub summary: Option<String>,
    /// Its poster and backdrop candidates, best first.
    pub posters: Vec<String>,
    pub backdrops: Vec<String>,
    /// Its films, in the provider's order.
    pub parts: Vec<BoxSetPartInfo>,
}

/// A film the provider lists in a box set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSetPartInfo {
    /// The provider's own id for the movie.
    pub id: String,
    pub title: String,
    /// Its release, `YYYY-MM-DD`.
    pub date: Option<String>,
}

/// A box set whose parts are to be read from its provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSetToFetch {
    pub id: Uuid,
    pub provider: String,
    pub provider_id: String,
    /// The mark it's read for: cleared when it's written, unless a film's
    /// metadata raised it again meanwhile.
    pub stale: i64,
    /// The first movie library holding one of its films: its language is
    /// the set's.
    pub library: Uuid,
}

/// A box set, as it's kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSetEntry {
    pub id: Uuid,
    pub provider: String,
    pub provider_id: String,
    pub name: String,
    pub sort_name: String,
    pub summary: Option<String>,
    pub hidden: bool,
    pub created: i64,
    pub seq: i64,
}

/// One of a box set's films, as a profile sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxSetPart {
    /// A film here the profile may see.
    Here(Uuid),
    /// One the server doesn't have, given only to a profile that sees the
    /// whole server: the provider's id for it, its title and year, no
    /// picture.
    Missing { id: String, title: String, year: Option<i32> },
}

/// A choice to make of a box set's poster or backdrop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxSetArt {
    /// TMDB's own, where it has one; else automatic.
    Tmdb,
    /// The automatic one, over TMDB's: the cover composed from its films,
    /// or its first film's backdrop.
    Automatic,
    /// No backdrop: not a poster's choice.
    None,
    /// One of its films' posters: not a backdrop's choice.
    Film(Uuid),
    /// A picture in the blob store, uploaded or fetched from a link.
    Own { hash: String, width: Option<i64>, height: Option<i64> },
}

/// What's chosen for a box set's poster or backdrop, and what's to choose
/// from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BoxSetPictures {
    /// `tmdb`, `automatic`, `none`, `film` or `own`.
    pub chosen: String,
    /// The film whose poster is chosen.
    pub film: Option<Uuid>,
    /// TMDB's own: its row's id, and its picture once fetched.
    pub tmdb: Option<BoxSetPoster>,
    /// A picture of its own chosen (uploaded or fetched from a link).
    pub own: Option<Picture>,
    /// Its films' pictures of the kind, in release order (every film's,
    /// for administrators).
    pub films: Vec<(Uuid, Picture)>,
}

/// A box set as a profile sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSetView {
    pub set: BoxSetEntry,
    /// Its films the profile may see, and for a profile that sees the
    /// whole server the ones the server doesn't have, in release order.
    pub parts: Vec<BoxSetPart>,
    /// How many of its films the profile may see, in any library it sees.
    pub have: usize,
    /// How many films it has in all; only for a profile that sees the
    /// whole server.
    pub of: Option<usize>,
    /// The years its films span, from the provider's dates (only those the
    /// profile is given).
    pub years: Option<(i32, i32)>,
    /// Its cover as the profile sees it: a film's poster an administrator
    /// chose, where it may see the film; else one uploaded; else TMDB's
    /// (unless Automatic was chosen); else composed from its films' posters
    /// it may see; none when none of them has one.
    pub cover: Option<Cover>,
    /// Its backdrop: one uploaded, else TMDB's (unless Automatic or None
    /// was chosen), else its first film's the profile may see; none when
    /// None was chosen.
    pub backdrop: Option<Cover>,
}

/// One of a box set's poster choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSetPoster {
    /// What a choice names: the box set's own picture's id, or the film's.
    pub id: Uuid,
    /// `provider` for the set's own, `film` for a film's, `owner` for one
    /// chosen that's neither any more.
    pub source: String,
    /// The film, for a film's poster.
    pub film: Option<Uuid>,
    /// Its hash, once fetched; its address otherwise.
    pub hash: Option<String>,
    pub url: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub chosen: bool,
}

/// What a film of a box set is, as one of a profile's queries reads it.
struct Film {
    set: Uuid,
    work: Uuid,
    /// Its provider id, to find its part.
    provider_id: Option<String>,
    date: Option<String>,
    year: Option<i64>,
    in_library: bool,
}

/// A year from a `YYYY-MM-DD` date.
fn year_of(date: Option<&str>) -> Option<i32> {
    date.and_then(|d| d.get(..4)).and_then(|y| y.parse().ok())
}

impl Catalog {
    /// `provider`'s box sets whose parts are to be read, after `after` by
    /// id, at most `limit`, with the library whose language each is read
    /// in. One whose films are in no movie library waits.
    pub async fn box_sets_to_fetch(
        &self,
        provider: &str,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<BoxSetToFetch>, CatalogError> {
        let limit = i64::from(limit);
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", provider AS "provider!", provider_id AS "provider_id!", stale AS "stale!",
                      library AS "library!: Uuid" FROM (
                   SELECT s.id, s.provider, s.provider_id, s.stale,
                          (SELECT v.library_id FROM work_box_sets b JOIN library_works v ON v.work_id = b.work_id
                           JOIN libraries l ON l.id = v.library_id
                           WHERE b.provider = s.provider AND b.value = s.provider_id AND l.kind = 'movies'
                           ORDER BY l.created, l.id LIMIT 1) AS library
                   FROM box_sets s
                   WHERE s.stale > 0 AND s.provider = ?1 AND (?2 IS NULL OR s.id > ?2))
               WHERE library IS NOT NULL ORDER BY id LIMIT ?3"#,
            provider,
            after,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| BoxSetToFetch {
                id: r.id,
                provider: r.provider,
                provider_id: r.provider_id,
                stale: r.stale,
                library: r.library,
            })
            .collect())
    }

    /// A box set's parts couldn't be read from the provider for good (it
    /// has no such set): it's asked again when one of its films is
    /// refreshed.
    pub async fn box_set_not_found(&self, id: Uuid, stale: i64) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE box_sets SET stale = 0 WHERE id = ?1 AND stale = ?2", id, stale).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Writes what the provider says of box set `id`, read for its mark
    /// `stale`: its name, summary, parts and pictures. False when it's gone.
    pub async fn write_box_set_info(&self, id: Uuid, stale: i64, info: &BoxSetInfo) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let name: String = info.name.trim().chars().take(BOX_SET_NAME_AT_MOST).collect();
        let summary = info
            .summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(BOX_SET_SUMMARY_AT_MOST).collect::<String>());
        let seq = next_seq(&mut tx).await?;
        let before =
            sqlx::query_scalar!("SELECT name FROM box_sets WHERE id = ?1", id).fetch_optional(&mut *tx).await?;
        let Some(before) = before else {
            return Ok(false);
        };
        // A provider that gives no name keeps the one its films gave.
        let name = if name.is_empty() { before.clone() } else { name };
        let sort_name = crate::sort_title(&name);
        sqlx::query!(
            "UPDATE box_sets SET name = ?2, sort_name = ?3, summary = ?4, parts_fetched = ?5, seq = ?6,
                                 stale = CASE WHEN stale = ?7 THEN 0 ELSE stale END
             WHERE id = ?1",
            id,
            name,
            sort_name,
            summary,
            now,
            seq,
            stale
        )
        .execute(&mut *tx)
        .await?;
        if name != before {
            sqlx::query!("UPDATE search_names SET name = ?2 WHERE kind = 'box_set' AND id = ?1", id, name)
                .execute(&mut *tx)
                .await?;
        }
        // Its parts in release order, the provider's where dates tie, and
        // those without a date last.
        let mut parts: Vec<(usize, &BoxSetPartInfo)> =
            info.parts.iter().take(BOX_SET_PARTS_AT_MOST).enumerate().collect();
        parts.sort_by(|(a, x), (b, y)| {
            (x.date.is_none(), x.date.as_deref(), *a).cmp(&(y.date.is_none(), y.date.as_deref(), *b))
        });
        sqlx::query!("DELETE FROM box_set_parts WHERE box_set_id = ?1", id).execute(&mut *tx).await?;
        let mut seen = std::collections::HashSet::new();
        for (position, (_, part)) in parts.into_iter().filter(|(_, p)| seen.insert(p.id.clone())).enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            let title: String = part.title.trim().chars().take(BOX_SET_NAME_AT_MOST).collect();
            let date = part.date.as_deref().filter(|d| !d.is_empty());
            sqlx::query!(
                "INSERT INTO box_set_parts (box_set_id, position, provider_id, title, date) VALUES (?1, ?2, ?3, ?4, ?5)",
                id,
                position,
                part.id,
                title,
                date
            )
            .execute(&mut *tx)
            .await?;
        }
        for (kind, urls) in [("poster", &info.posters), ("backdrop", &info.backdrops)] {
            provider_pictures(&mut tx, &self.context, id, kind, urls).await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Box set `id` as it's kept.
    pub async fn box_set_entry(&self, id: Uuid) -> Result<Option<BoxSetEntry>, CatalogError> {
        Ok(entries(self, Some(&[id])).await?.pop())
    }

    /// The box sets listed in `library` for a profile with `access`: those
    /// with at least two of their films there that it may see, by name.
    /// Hidden ones only with `with_hidden` (administrators).
    pub async fn library_box_sets(
        &self,
        access: &Access,
        library: Uuid,
        with_hidden: bool,
    ) -> Result<Vec<BoxSetView>, CatalogError> {
        if !access.sees_library(library) {
            return Ok(Vec::new());
        }
        let films = self.films(access, None, Some(library), with_hidden).await?;
        let mut in_library: HashMap<Uuid, usize> = HashMap::new();
        for film in films.iter().filter(|f| f.in_library) {
            *in_library.entry(film.set).or_default() += 1;
        }
        let listed: Vec<Uuid> =
            in_library.into_iter().filter(|(_, n)| *n >= BOX_SET_LISTED_FROM).map(|(set, _)| set).collect();
        let mut views = self.views(access, &listed, &films).await?;
        views.sort_by(|a, b| a.set.sort_name.cmp(&b.set.sort_name).then(a.set.id.cmp(&b.set.id)));
        Ok(views)
    }

    /// [`Catalog::library_box_sets`] a page at a time, by keyset
    /// (api.md#listings): at most `limit` after the set named by `after`
    /// (its sort name and id), only they read whole; and how many are
    /// listed in all.
    pub async fn library_box_sets_after(
        &self,
        access: &Access,
        library: Uuid,
        with_hidden: bool,
        after: Option<(&str, Uuid)>,
        limit: usize,
    ) -> Result<BoxSetsPage, CatalogError> {
        if !access.sees_library(library) {
            return Ok(BoxSetsPage::default());
        }
        let films = self.films(access, None, Some(library), with_hidden).await?;
        let mut in_library: HashMap<Uuid, usize> = HashMap::new();
        for film in films.iter().filter(|f| f.in_library) {
            *in_library.entry(film.set).or_default() += 1;
        }
        let listed: Vec<Uuid> =
            in_library.into_iter().filter(|(_, n)| *n >= BOX_SET_LISTED_FROM).map(|(set, _)| set).collect();
        // By name (the entries come so), those after the place.
        let named: Vec<BoxSetEntry> = entries(self, Some(&listed))
            .await?
            .into_iter()
            .filter(|set| after.is_none_or(|(name, id)| (set.sort_name.as_str(), set.id) > (name, id)))
            .collect();
        // Read whole a few at a time, one more than the page, so a set with
        // none of its films for the profile is passed over.
        let mut page: Vec<BoxSetView> = Vec::with_capacity(limit + 1);
        let mut rest = named.iter().map(|set| set.id);
        while page.len() <= limit {
            let ids: Vec<Uuid> = rest.by_ref().take(limit + 1 - page.len()).collect();
            if ids.is_empty() {
                break;
            }
            page.extend(self.views(access, &ids, &films).await?);
        }
        let next = if page.len() > limit {
            page.truncate(limit);
            page.last().map(|v| (v.set.sort_name.clone(), v.set.id))
        } else {
            None
        };
        Ok(BoxSetsPage { items: page, total: i64::try_from(listed.len()).unwrap_or(i64::MAX), next })
    }

    /// Every box set a profile with `access` sees a film of, hidden ones
    /// only with `with_hidden`; with `at_least`, only those with that many
    /// films it may see; with `named`, only those a search for it finds
    /// ([`crate::found_by`]). By name.
    pub async fn box_sets_seen(
        &self,
        access: &Access,
        with_hidden: bool,
        at_least: usize,
        named: Option<&str>,
    ) -> Result<Vec<BoxSetView>, CatalogError> {
        let sets: Option<Vec<Uuid>> = match named {
            None => None,
            Some(named) => {
                let found = entries(self, None).await?.into_iter().filter(|s| crate::found_by(&s.name, named));
                Some(found.map(|s| s.id).collect())
            }
        };
        if sets.as_ref().is_some_and(Vec::is_empty) {
            return Ok(Vec::new());
        }
        let films = self.films(access, sets.as_deref(), None, with_hidden).await?;
        let mut counts: HashMap<Uuid, usize> = HashMap::new();
        for film in &films {
            *counts.entry(film.set).or_default() += 1;
        }
        let sets: Vec<Uuid> = counts.into_iter().filter(|(_, n)| *n >= at_least.max(1)).map(|(s, _)| s).collect();
        let mut views = self.views(access, &sets, &films).await?;
        views.sort_by(|a, b| a.set.sort_name.cmp(&b.set.sort_name).then(a.set.id.cmp(&b.set.id)));
        Ok(views)
    }

    /// The box sets named by `query` that a profile with `access` sees a
    /// film of, best first, at most `limit`: each word of the query the
    /// start of a word of the name, case, accents and punctuation aside. A
    /// hidden one is never found.
    pub async fn find_box_sets(
        &self,
        access: &Access,
        query: &str,
        limit: usize,
    ) -> Result<Vec<BoxSetView>, CatalogError> {
        let words = crate::fold(query);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let mut named: Vec<(u8, BoxSetEntry)> = entries(self, None)
            .await?
            .into_iter()
            .filter(|set| !set.hidden)
            .filter_map(|set| {
                let name = crate::fold(&set.name);
                // The name begun as typed first.
                let first = name.first().zip(words.first()).is_some_and(|(n, w)| n.starts_with(w.as_str()));
                crate::alike::starts_words_of(&words, &name).then_some((u8::from(!first), set))
            })
            .collect();
        named.sort_by(|(a, x), (b, y)| a.cmp(b).then(x.sort_name.cmp(&y.sort_name)));
        let ids: Vec<Uuid> = named.iter().map(|(_, s)| s.id).collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let films = self.films(access, Some(&ids), None, false).await?;
        // Those it sees a film of, the best `limit`, and only they read whole.
        let seen: std::collections::HashSet<Uuid> = films.iter().map(|f| f.set).collect();
        let ids: Vec<Uuid> = ids.into_iter().filter(|id| seen.contains(id)).take(limit).collect();
        let mut views = self.views(access, &ids, &films).await?;
        views.sort_by_key(|v| ids.iter().position(|id| *id == v.set.id));
        Ok(views)
    }

    /// Box set `id` as a profile with `access` sees it; `None` when it
    /// sees none of its films, or the set is hidden and `with_hidden`
    /// isn't asked (administrators).
    pub async fn box_set(
        &self,
        access: &Access,
        id: Uuid,
        with_hidden: bool,
    ) -> Result<Option<BoxSetView>, CatalogError> {
        let films = self.films(access, Some(&[id]), None, with_hidden).await?;
        if films.is_empty() {
            return Ok(None);
        }
        Ok(self.views(access, &[id], &films).await?.pop())
    }

    /// The box set `work` is in, as a profile with `access` sees it, with
    /// its parts trimmed to the films here. `None` when the profile
    /// doesn't see the work, it's in none, the set is hidden (to
    /// everyone), or the profile sees no other of its films and doesn't
    /// see the whole server.
    pub async fn work_box_set(&self, access: &Access, work: Uuid) -> Result<Option<BoxSetView>, CatalogError> {
        let set = sqlx::query_scalar!(
            r#"SELECT s.id AS "id!: Uuid" FROM work_box_sets b
               JOIN box_sets s ON s.provider = b.provider AND s.provider_id = b.value
               WHERE b.work_id = ?1 AND s.hidden = 0 LIMIT 1"#,
            work
        )
        .fetch_optional(self.db.read())
        .await?;
        let Some(set) = set else {
            return Ok(None);
        };
        let films = self.films(access, Some(&[set]), None, false).await?;
        if !films.iter().any(|f| f.work == work) {
            return Ok(None);
        }
        if films.len() < 2 && !access.is_everything() {
            return Ok(None);
        }
        let Some(mut view) = self.views(access, &[set], &films).await?.pop() else {
            return Ok(None);
        };
        // The films here only, and the years they span.
        let parts = self.parts_of(&[set]).await?;
        let here = ordered_with_dates(set, parts.get(&set).map_or(&[], Vec::as_slice), &films);
        view.parts.retain(|p| matches!(p, BoxSetPart::Here(_)));
        view.years = span(here.iter().filter(|(p, _)| matches!(p, BoxSetPart::Here(_))).filter_map(|(_, y)| *y));
        Ok(Some(view))
    }

    /// The films of box set `id` a profile with `access` may see, in
    /// release order: what playing it queues.
    pub async fn box_set_films(&self, access: &Access, id: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        Ok(self
            .box_set(access, id, false)
            .await?
            .map(|view| {
                view.parts
                    .into_iter()
                    .filter_map(|p| match p {
                        BoxSetPart::Here(work) => Some(work),
                        BoxSetPart::Missing { .. } => None,
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// The box set every one of `works` is a film of, when they're at least
    /// two films of one: what a Plex collection that's one of TMDB's film
    /// series stands as (plex.md#plex-collections-that-are-box-sets).
    pub async fn box_set_holding(&self, works: &[Uuid]) -> Result<Option<Uuid>, CatalogError> {
        let distinct: std::collections::HashSet<Uuid> = works.iter().copied().collect();
        if distinct.len() < BOX_SET_LISTED_FROM {
            return Ok(None);
        }
        let wanted = crate::ids_json(works);
        let rows = sqlx::query!(
            r#"SELECT s.id AS "id!: Uuid", COUNT(DISTINCT b.work_id) AS "n!: i64"
               FROM work_box_sets b JOIN box_sets s ON s.provider = b.provider AND s.provider_id = b.value
               JOIN works w ON w.id = b.work_id
               WHERE b.work_id IN (SELECT unhex(value) FROM json_each(?1)) AND w.kind = 'movie'
               GROUP BY s.id"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(match rows.as_slice() {
            [one] if usize::try_from(one.n).is_ok_and(|n| n == distinct.len()) => Some(one.id),
            _ => None,
        })
    }

    /// Hides box set `id`, or shows it again. False when it isn't there.
    pub async fn hide_box_set(&self, id: Uuid, hidden: bool) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let changed = sqlx::query!("UPDATE box_sets SET hidden = ?2, seq = ?3 WHERE id = ?1", id, hidden, seq)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        Ok(changed > 0)
    }

    /// Box set `id`'s picture of `kind` (`poster` or `backdrop`) that's the
    /// same whoever sees it: its own, else TMDB's unless Automatic or none
    /// was chosen over it. With whether a film's poster is chosen, which
    /// comes before it for whoever sees that film.
    pub async fn box_set_own_picture(&self, id: Uuid, kind: &str) -> Result<(Option<Picture>, bool), CatalogError> {
        let own = self.own_pictures(&[id], kind).await?.remove(&id).unwrap_or_default();
        let picture = match own.choice.as_deref() {
            Some("none") => None,
            Some("automatic") => own.own,
            _ => own.own.or(own.tmdb),
        };
        Ok((picture, own.film.is_some()))
    }

    /// Box set `id`'s pictures of `kind` (`poster` or `backdrop`) to
    /// choose from, and what's chosen: as administrators see it.
    pub async fn box_set_pictures(&self, id: Uuid, kind: &str) -> Result<BoxSetPictures, CatalogError> {
        let choice = sqlx::query_scalar!(
            "SELECT CASE WHEN ?2 = 'poster' THEN poster_choice ELSE backdrop_choice END AS choice
             FROM box_sets WHERE id = ?1",
            id,
            kind
        )
        .fetch_optional(self.db.read())
        .await?
        .flatten();
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", source, blob, url, width, height, film_id AS "film?: Uuid"
               FROM artwork WHERE box_set_id = ?1 AND kind = ?2
               ORDER BY source = 'owner' DESC, rank, id"#,
            id,
            kind
        )
        .fetch_all(self.db.read())
        .await?;
        let picture = |blob: Option<&str>, width, height| {
            blob.and_then(hash_of).map(|hash| Picture {
                kind: kind.to_owned(),
                hash: hash.to_owned(),
                width,
                height,
                tone: None,
            })
        };
        // The one shown ([`Catalog::own_pictures`]): the first fetched, else
        // the first, still to come.
        let provided = || rows.iter().filter(|r| r.source == "provider");
        let shown = provided().find(|r| r.blob.as_deref().and_then(hash_of).is_some()).or_else(|| provided().next());
        let tmdb = shown.map(|r| BoxSetPoster {
            id: r.id,
            source: "provider".to_owned(),
            film: None,
            hash: r.blob.as_deref().and_then(hash_of).map(str::to_owned),
            url: r.url.clone(),
            width: r.width,
            height: r.height,
            chosen: false,
        });
        let film = rows.iter().find_map(|r| if r.source == "owner" { r.film } else { None });
        let own = rows
            .iter()
            .filter(|r| r.source == "owner" && r.film.is_none())
            .find_map(|r| picture(r.blob.as_deref(), r.width, r.height));
        let films = self.films(&Access::everything(), Some(&[id]), None, true).await?;
        let works: Vec<Uuid> = self
            .ordered(id, &films)
            .await?
            .into_iter()
            .filter_map(|p| if let BoxSetPart::Here(w) = p { Some(w) } else { None })
            .collect();
        let pictures = self.chosen_pictures(&works, kind).await?;
        let chosen = match (choice.as_deref(), film, &own, &tmdb) {
            (Some("none"), ..) => "none",
            (_, Some(_), ..) => "film",
            (_, _, Some(_), _) => "own",
            (Some("automatic"), ..) | (_, _, _, None) => "automatic",
            _ => "tmdb",
        };
        Ok(BoxSetPictures {
            chosen: chosen.to_owned(),
            film,
            tmdb,
            own,
            films: works.into_iter().filter_map(|w| pictures.get(&w).map(|p| (w, p.clone()))).collect(),
        })
    }

    /// Whether `art` may be box set `id`'s picture of `kind`: not a film's
    /// for a backdrop, not none for a poster, not a film of another set.
    /// Asked of every pick before any is written, so a change is all or
    /// nothing.
    async fn box_set_art_fits(&self, id: Uuid, kind: &str, art: &BoxSetArt) -> Result<bool, CatalogError> {
        let poster = kind == "poster";
        if !poster && kind != "backdrop" {
            return Ok(false);
        }
        Ok(match art {
            BoxSetArt::None => !poster,
            BoxSetArt::Film(_) if !poster => false,
            BoxSetArt::Film(film) => {
                let films = self.films(&Access::everything(), Some(&[id]), None, true).await?;
                films.iter().any(|f| f.work == *film)
            }
            _ => true,
        })
    }

    /// Chooses box set `id`'s picture of `kind`: false when there's no
    /// such set, or the choice isn't one of its (a film's for a backdrop,
    /// none for a poster, a film not of the set).
    pub async fn set_box_set_art(&self, id: Uuid, kind: &str, art: BoxSetArt) -> Result<bool, CatalogError> {
        Ok(self.set_box_set_arts(id, vec![(kind, art)]).await?.is_none())
    }

    /// Chooses several of box set `id`'s pictures together, in one
    /// transaction: all or none. The kind of the first that isn't one of
    /// its (as [`Catalog::set_box_set_art`] says), and nothing written;
    /// `None` once written.
    pub async fn set_box_set_arts<'k>(
        &self,
        id: Uuid,
        picks: Vec<(&'k str, BoxSetArt)>,
    ) -> Result<Option<&'k str>, CatalogError> {
        for (kind, art) in &picks {
            if !self.box_set_art_fits(id, kind, art).await? {
                return Ok(Some(kind));
            }
        }
        let mut tx = self.db.write().await?;
        if sqlx::query_scalar!("SELECT 1 AS one FROM box_sets WHERE id = ?1", id)
            .fetch_optional(&mut *tx)
            .await?
            .is_none()
        {
            return Ok(picks.first().map(|(kind, _)| *kind));
        }
        for (kind, art) in picks {
            let poster = kind == "poster";
            sqlx::query!("DELETE FROM artwork WHERE box_set_id = ?1 AND kind = ?2 AND source = 'owner'", id, kind)
                .execute(&mut *tx)
                .await?;
            // The provider's best stays chosen beneath an owner's choice.
            let choice = match &art {
                BoxSetArt::Automatic => Some("automatic"),
                BoxSetArt::None => Some("none"),
                _ => None,
            };
            let row = self.context.new_id();
            match art {
                BoxSetArt::Film(film) => {
                    sqlx::query!(
                        "INSERT INTO artwork (id, box_set_id, film_id, kind, source, chosen, fetch_tier)
                         VALUES (?1, ?2, ?3, 'poster', 'owner', 1, 0)",
                        row,
                        id,
                        film
                    )
                    .execute(&mut *tx)
                    .await?;
                }
                BoxSetArt::Own { hash, width, height } => {
                    let blob = blob_of(&hash);
                    sqlx::query!(
                        "INSERT INTO artwork (id, box_set_id, kind, source, blob, width, height, chosen, fetch_tier)
                         VALUES (?1, ?2, ?3, 'owner', ?4, ?5, ?6, 1, CASE WHEN ?3 = 'poster' THEN 0 ELSE 1 END)",
                        row,
                        id,
                        kind,
                        blob,
                        width,
                        height
                    )
                    .execute(&mut *tx)
                    .await?;
                }
                BoxSetArt::Tmdb | BoxSetArt::Automatic | BoxSetArt::None => {}
            }
            let seq = next_seq(&mut tx).await?;
            if poster {
                sqlx::query!("UPDATE box_sets SET poster_choice = ?2, seq = ?3 WHERE id = ?1", id, choice, seq)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query!("UPDATE box_sets SET backdrop_choice = ?2, seq = ?3 WHERE id = ?1", id, choice, seq)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(None)
    }

    /// One of box set `id`'s own pictures at `url`, fetched to be chosen
    /// from, is kept as `hash`.
    pub async fn box_set_option_fetched(
        &self,
        id: Uuid,
        url: &str,
        hash: &str,
        width: u32,
        height: u32,
    ) -> Result<(), CatalogError> {
        let blob = blob_of(hash);
        let (width, height) = (i64::from(width), i64::from(height));
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "UPDATE artwork SET blob = ?3, width = ?4, height = ?5, fetch_tries = 0, fetch_retry_at = NULL,
                 fetch_error = NULL
             WHERE box_set_id = ?1 AND url = ?2 AND blob IS NULL",
            id,
            url,
            blob,
            width,
            height
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Each of `sets`' pictures of `kind` as chosen: the film whose
    /// poster an administrator chose, if one is; one uploaded; TMDB's,
    /// fetched; and the choice over TMDB's (`automatic`, `none`). In two
    /// queries.
    async fn own_pictures(&self, sets: &[Uuid], kind: &str) -> Result<HashMap<Uuid, OwnPictures>, CatalogError> {
        let ids = crate::ids_json(sets);
        let rows = sqlx::query!(
            r#"SELECT box_set_id AS "set!: Uuid", source, blob, width, height, film_id AS "film?: Uuid" FROM artwork
               WHERE box_set_id IN (SELECT unhex(value) FROM json_each(?1)) AND kind = ?2
               ORDER BY box_set_id, rank, id"#,
            ids,
            kind
        )
        .fetch_all(self.db.read())
        .await?;
        let choices = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", CASE WHEN ?2 = 'poster' THEN poster_choice ELSE backdrop_choice END AS choice
               FROM box_sets WHERE id IN (SELECT unhex(value) FROM json_each(?1))"#,
            ids,
            kind
        )
        .fetch_all(self.db.read())
        .await?;
        let mut out: HashMap<Uuid, OwnPictures> = HashMap::new();
        for c in choices {
            out.entry(c.id).or_default().choice = c.choice;
        }
        for r in rows {
            let own = out.entry(r.set).or_default();
            let picture = r.blob.as_deref().and_then(hash_of).map(|hash| Picture {
                kind: kind.to_owned(),
                hash: hash.to_owned(),
                width: r.width,
                height: r.height,
                tone: None,
            });
            match r.source.as_str() {
                "owner" if r.film.is_some() => own.film = own.film.or(r.film),
                "owner" => own.own = own.own.take().or(picture),
                "provider" => own.tmdb = own.tmdb.take().or(picture),
                _ => {}
            }
        }
        Ok(out)
    }

    /// The films of box sets a profile with `access` may see: of `sets`
    /// (all where `None`) with a film in `library` (any where `None`),
    /// hidden sets only with `with_hidden`. By their sets' ids.
    async fn films(
        &self,
        access: &Access,
        sets: Option<&[Uuid]>,
        library: Option<Uuid>,
        with_hidden: bool,
    ) -> Result<Vec<Film>, CatalogError> {
        let sets = sets.map(crate::ids_json);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"SELECT s.id AS "set!: Uuid", w.id AS "work!: Uuid", w.date, w.year,
                      (SELECT i.value FROM work_ids i WHERE i.work_id = w.id AND i.provider = s.provider
                       AND i.kind = 'movie' LIMIT 1) AS "provider_id?: String",
                      (?5 IS NOT NULL AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                                  AND v.library_id = ?5)) AS "in_library!: bool"
               FROM box_sets s
               JOIN work_box_sets b ON b.provider = s.provider AND b.value = s.provider_id
               JOIN works w ON w.id = b.work_id
               WHERE (?1 IS NULL OR s.id IN (SELECT unhex(value) FROM json_each(?1)))
                 AND (?4 OR s.hidden = 0)
                 AND (?5 IS NULL OR s.id IN (SELECT s2.id FROM box_sets s2
                     JOIN work_box_sets b2 ON b2.provider = s2.provider AND b2.value = s2.provider_id
                     JOIN library_works v2 ON v2.work_id = b2.work_id WHERE v2.library_id = ?5))
                 AND w.parent_id IS NULL
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?3, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?3, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY s.id, w.id"#,
            sets,
            libraries,
            rules,
            with_hidden,
            library
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| Film {
                set: r.set,
                work: r.work,
                provider_id: r.provider_id,
                date: r.date,
                year: r.year,
                in_library: r.in_library,
            })
            .collect())
    }

    /// Box set `set`'s parts in release order: its `films` (one set's,
    /// as a profile may see them), and the parts the server doesn't have.
    async fn ordered(&self, set: Uuid, films: &[Film]) -> Result<Vec<BoxSetPart>, CatalogError> {
        let parts = self.parts_of(&[set]).await?;
        Ok(ordered_with_dates(set, parts.get(&set).map_or(&[], Vec::as_slice), films)
            .into_iter()
            .map(|(part, _)| part)
            .collect())
    }

    /// The provider's parts of each of `sets`, in its order, in one query.
    async fn parts_of(&self, sets: &[Uuid]) -> Result<HashMap<Uuid, Vec<PartRow>>, CatalogError> {
        let ids = crate::ids_json(sets);
        let rows = sqlx::query!(
            r#"SELECT box_set_id AS "set!: Uuid", position, provider_id, title, date FROM box_set_parts
               WHERE box_set_id IN (SELECT unhex(value) FROM json_each(?1)) ORDER BY box_set_id, position"#,
            ids
        )
        .fetch_all(self.db.read())
        .await?;
        let mut parts: HashMap<Uuid, Vec<PartRow>> = HashMap::new();
        for r in rows {
            parts.entry(r.set).or_default().push(PartRow {
                position: r.position,
                provider_id: r.provider_id,
                title: r.title,
                date: r.date,
            });
        }
        Ok(parts)
    }

    /// The views of `sets` a profile with `access` sees, from `films`: a
    /// few queries for them all, not for each.
    async fn views(&self, access: &Access, sets: &[Uuid], films: &[Film]) -> Result<Vec<BoxSetView>, CatalogError> {
        if sets.is_empty() {
            return Ok(Vec::new());
        }
        let whole = access.is_everything();
        let parts = self.parts_of(sets).await?;
        let mut posters_of = self.own_pictures(sets, "poster").await?;
        let mut backdrops_of = self.own_pictures(sets, "backdrop").await?;
        let mut views = Vec::with_capacity(sets.len());
        for set in entries(self, Some(sets)).await? {
            let ordered = ordered_with_dates(set.id, parts.get(&set.id).map_or(&[], Vec::as_slice), films);
            let have = ordered.iter().filter(|(p, _)| matches!(p, BoxSetPart::Here(_))).count();
            if have == 0 {
                continue;
            }
            let given: Vec<(BoxSetPart, Option<i32>)> =
                ordered.into_iter().filter(|(p, _)| whole || matches!(p, BoxSetPart::Here(_))).collect();
            let of = whole.then_some(given.len());
            let years = span(given.iter().filter_map(|(_, y)| *y));
            let parts: Vec<BoxSetPart> = given.into_iter().map(|(p, _)| p).collect();
            views.push(BoxSetView { set, parts, have, of, years, cover: None, backdrop: None });
        }
        let works: Vec<Uuid> = views
            .iter()
            .flat_map(|v| v.parts.iter().filter_map(|p| if let BoxSetPart::Here(w) = p { Some(*w) } else { None }))
            .collect();
        let posters = self.chosen_pictures(&works, "poster").await?;
        let backdrops = self.chosen_pictures(&works, "backdrop").await?;
        let mut out = Vec::with_capacity(views.len());
        for mut view in views {
            let own = posters_of.remove(&view.set.id).unwrap_or_default();
            let films: Vec<Uuid> =
                view.parts.iter().filter_map(|p| if let BoxSetPart::Here(w) = p { Some(*w) } else { None }).collect();
            // A film's poster an administrator chose, as that film's is
            // now, for a profile that may see it; else one uploaded; else
            // the set's own from the provider, unless Automatic was chosen;
            // else composed from its first films the profile may see, never
            // one it may not.
            let automatic = own.choice.as_deref() == Some("automatic");
            view.cover = own
                .film
                .and_then(|f| posters.get(&f).map(|p| Cover::Work(f, p.clone())))
                .or_else(|| own.own.map(Cover::Own))
                .or_else(|| own.tmdb.filter(|_| !automatic).map(Cover::Own))
                .or_else(|| {
                    let works: Vec<Uuid> =
                        films.iter().filter(|w| posters.contains_key(w)).take(COVER_WORKS).copied().collect();
                    crate::covers::composed(crate::CoverShape::Poster, &works, &posters).map(Cover::Composed)
                });
            let own = backdrops_of.remove(&view.set.id).unwrap_or_default();
            view.backdrop = match own.choice.as_deref() {
                Some("none") => None,
                choice => own
                    .own
                    .map(Cover::Own)
                    .or_else(|| own.tmdb.filter(|_| choice != Some("automatic")).map(Cover::Own))
                    .or_else(|| films.iter().find_map(|w| backdrops.get(w).map(|p| Cover::Work(*w, p.clone())))),
            };
            out.push(view);
        }
        Ok(out)
    }
}

/// A page of a library's box sets, how many it lists in all, and where the
/// next page starts (the last one's sort name and id), if there's one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoxSetsPage {
    pub items: Vec<BoxSetView>,
    pub total: i64,
    pub next: Option<(String, Uuid)>,
}

/// A box set's pictures of a kind as chosen (see [`Catalog::own_pictures`]).
#[derive(Debug, Default)]
struct OwnPictures {
    /// The film whose poster an administrator chose.
    film: Option<Uuid>,
    /// One uploaded or fetched from a link.
    own: Option<Picture>,
    /// TMDB's, once fetched.
    tmdb: Option<Picture>,
    /// `automatic` or `none` over TMDB's.
    choice: Option<String>,
}

/// A part of a box set as its provider lists it.
struct PartRow {
    position: i64,
    provider_id: String,
    title: String,
    date: Option<String>,
}

/// The first and last of `years`.
fn span(years: impl Iterator<Item = i32>) -> Option<(i32, i32)> {
    years.fold(None, |span, y| Some(span.map_or((y, y), |(a, b): (i32, i32)| (a.min(y), b.max(y)))))
}

/// Box set `set`'s parts in release order, each with its year: its
/// `films` (as a profile may see them, by their sets as
/// [`Catalog::films`] has them; other sets' are passed over), and its
/// provider's `parts` the server doesn't have.
fn ordered_with_dates(set: Uuid, parts: &[PartRow], films: &[Film]) -> Vec<(BoxSetPart, Option<i32>)> {
    let first = films.partition_point(|f| f.set < set);
    let mut here: Vec<&Film> = films[first..].iter().take_while(|f| f.set == set).collect();
    // Each part by its place: no date last, then its date, then the
    // provider's position.
    type Place = (bool, String, i64);
    let mut keyed: Vec<(Place, BoxSetPart, Option<i32>)> = Vec::new();
    for part in parts {
        let found = here.iter().position(|f| f.provider_id.as_deref() == Some(part.provider_id.as_str()));
        let date = part.date.clone();
        match found {
            Some(at) => {
                let film = here.remove(at);
                let date = date.or_else(|| film.date.clone());
                let year = year_of(date.as_deref()).or(film.year.and_then(|y| i32::try_from(y).ok()));
                keyed.push((
                    (date.is_none(), date.unwrap_or_default(), part.position),
                    BoxSetPart::Here(film.work),
                    year,
                ));
            }
            None => {
                let year = year_of(date.as_deref());
                keyed.push((
                    (date.is_none(), date.unwrap_or_default(), part.position),
                    BoxSetPart::Missing { id: part.provider_id.clone(), title: part.title.clone(), year },
                    year,
                ));
            }
        }
    }
    // Films here the provider's parts don't list (or not yet read), by
    // their own dates.
    for film in here {
        let date = film.date.clone().or_else(|| film.year.map(|y| y.to_string()));
        let year = year_of(date.as_deref());
        keyed.push(((date.is_none(), date.unwrap_or_default(), i64::MAX), BoxSetPart::Here(film.work), year));
    }
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    keyed.into_iter().map(|(_, part, year)| (part, year)).collect()
}

/// The box sets named, as they're kept; every one where `None`.
async fn entries(catalog: &Catalog, ids: Option<&[Uuid]>) -> Result<Vec<BoxSetEntry>, CatalogError> {
    let ids = ids.map(crate::ids_json);
    let rows = sqlx::query!(
        r#"SELECT id AS "id!: Uuid", provider, provider_id, name, sort_name, summary, hidden AS "hidden!: bool",
                  created, seq
           FROM box_sets WHERE (?1 IS NULL OR id IN (SELECT unhex(value) FROM json_each(?1)))
           ORDER BY sort_name, id"#,
        ids
    )
    .fetch_all(catalog.db.read())
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| BoxSetEntry {
            id: r.id,
            provider: r.provider,
            provider_id: r.provider_id,
            name: r.name,
            sort_name: r.sort_name,
            summary: r.summary,
            hidden: r.hidden,
            created: r.created,
            seq: r.seq,
        })
        .collect())
}

/// Keep fetched pictures and retry dates when the provider lists them again.
async fn provider_pictures(
    tx: &mut Tx,
    context: &context::Context,
    id: Uuid,
    kind: &str,
    urls: &[String],
) -> Result<(), CatalogError> {
    let listed = serde_json::json!(urls).to_string();
    sqlx::query!(
        "DELETE FROM artwork WHERE box_set_id = ?1 AND kind = ?2 AND source = 'provider'
                 AND url NOT IN (SELECT value FROM json_each(?3))",
        id,
        kind,
        listed
    )
    .execute(&mut **tx)
    .await?;
    for (rank, url) in urls.iter().enumerate() {
        let rank = i64::try_from(rank).unwrap_or(i64::MAX);
        let updated = sqlx::query!(
            "UPDATE artwork SET rank = ?4 WHERE box_set_id = ?1 AND kind = ?2
                                    AND source = 'provider' AND url = ?3",
            id,
            kind,
            url,
            rank
        )
        .execute(&mut **tx)
        .await?;
        if updated.rows_affected() == 0 {
            let row = context.new_id();
            sqlx::query!(
                "INSERT INTO artwork (id, box_set_id, kind, source, url, rank, fetch_tier)
                 VALUES (?1, ?2, ?3, 'provider', ?4, ?5, CASE WHEN ?3 = 'poster' THEN 0 ELSE 1 END)",
                row,
                id,
                kind,
                url,
                rank
            )
            .execute(&mut **tx)
            .await?;
        }
    }
    rank_set(tx, id, kind, context.now_ms()).await
}

/// As for a work, move lasting failures behind the other candidates.
/// Owner choices are applied separately when the set is shown.
pub(crate) async fn rank_set(tx: &mut Tx, id: Uuid, kind: &str, now: i64) -> Result<(), CatalogError> {
    let passing = now.saturating_add(context::ms(crate::artwork::FETCH_AGAIN_AT_MOST));
    sqlx::query!(
        "UPDATE artwork SET rank = ranked.n, chosen = (ranked.n = 0)
         FROM (SELECT id AS this, ROW_NUMBER() OVER (
                   ORDER BY blob IS NULL AND fetch_retry_at IS NOT NULL AND fetch_retry_at > ?3, rank, id) - 1 AS n
               FROM artwork WHERE box_set_id = ?1 AND kind = ?2 AND source = 'provider') AS ranked
         WHERE id = ranked.this AND (rank != ranked.n OR chosen != (ranked.n = 0))",
        id,
        kind,
        passing
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Writes the box set `work`'s provider says it's in (none removes it):
/// the set is made if it's new, and asked of the provider again, as its
/// films' refreshes ask (catalog.md#box-sets).
pub(crate) async fn write_box_set(
    tx: &mut Tx,
    context: &context::Context,
    work: Uuid,
    provider: &str,
    box_set: Option<&BoxSet>,
) -> Result<(), CatalogError> {
    match box_set {
        Some(set) => {
            let title: String = set.title.trim().chars().take(BOX_SET_NAME_AT_MOST).collect();
            let title = if title.is_empty() { set.id.clone() } else { title };
            sqlx::query!(
                "INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (work_id, provider) DO UPDATE SET value = excluded.value, title = excluded.title",
                work,
                provider,
                set.id,
                title
            )
            .execute(&mut **tx)
            .await?;
            let made = sqlx::query_scalar!(
                r#"SELECT id AS "id!: Uuid" FROM box_sets WHERE provider = ?1 AND provider_id = ?2"#,
                provider,
                set.id
            )
            .fetch_optional(&mut **tx)
            .await?;
            let seq = next_seq(tx).await?;
            match made {
                Some(id) => {
                    sqlx::query!("UPDATE box_sets SET stale = stale + 1, seq = ?2 WHERE id = ?1", id, seq)
                        .execute(&mut **tx)
                        .await?;
                }
                None => {
                    let id = context.new_id();
                    let sort_name = crate::sort_title(&title);
                    let now = context.now_ms();
                    sqlx::query!(
                        "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        id,
                        provider,
                        set.id,
                        title,
                        sort_name,
                        now,
                        seq
                    )
                    .execute(&mut **tx)
                    .await?;
                    sqlx::query!("INSERT INTO search_names (kind, id, name) VALUES ('box_set', ?1, ?2)", id, title)
                        .execute(&mut **tx)
                        .await?;
                }
            }
        }
        None => {
            sqlx::query!("DELETE FROM work_box_sets WHERE work_id = ?1 AND provider = ?2", work, provider)
                .execute(&mut **tx)
                .await?;
        }
    }
    Ok(())
}
