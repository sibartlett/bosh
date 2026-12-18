//! Discover (catalog.md#discover): rows for finding something to watch,
//! across every library a profile sees and, for a profile shown titles
//! that aren't here, beyond them.
//!
//! Which titles each row may hold is worked out once a day for the server
//! ([`Catalog::work_out_discover`]): TMDB's lists (trending this week,
//! popular, coming to cinemas) by TMDB's ids, and the libraries' own
//! (highly rated, two genres, a network and a studio) by work. On every
//! visit ([`Catalog::discover`]) the profile's [`Access`] and what it has
//! watched are applied, its own rows are added (Because you watched, and
//! its followed shows' coming episodes), TMDB's ids are matched to works
//! here first, and the thresholds are counted after all that: a row needs
//! [`DISCOVER_ROW_AT_LEAST`] titles, and the page [`DISCOVER_ROWS_AT_LEAST`]
//! rows.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::collections::TOP_RATED_VOTES;
use crate::not_here::{Kept, NewTitle, TitleNotHere, keepable};
use crate::{Access, BoxSetFilms, Catalog, CatalogError, WatchStatus};

/// The fewest titles a row shows: one line of posters.
pub const DISCOVER_ROW_AT_LEAST: usize = 6;
/// The fewest rows Discover shows; with fewer, it leaves the profile's
/// navigation.
pub const DISCOVER_ROWS_AT_LEAST: usize = 3;
/// The most titles a row shows.
pub(crate) const DISCOVER_ROW_AT_MOST: usize = 20;

/// How often the rows are worked out, and TMDB's lists fetched: a day.
pub const DISCOVER_EVERY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long after TMDB's lists couldn't be fetched they're asked for
/// again, and how often the libraries' lists are worked out again while
/// movies and shows arrive: an hour.
const AN_HOUR_MS: i64 = 60 * 60 * 1000;
/// How early what's due is taken as due: the job looks each hour, and what
/// it last did was stamped a little after it started.
const SLACK_MS: i64 = 5 * 60 * 1000;
/// The most works each of the libraries' lists keeps, so enough are left
/// once a profile's Access and what it watched are applied.
const LIBRARY_LIST_AT_MOST: i64 = 200;
/// How lately a title was finished to be Because you watched's, and an
/// episode watched to follow its show (automation.md#following): 60 days.
const LATELY_MS: i64 = 60 * 24 * 60 * 60 * 1000;
/// How far ahead Coming soon looks, in days.
const COMING_DAYS: i64 = 90;
/// The most titles finished lately (a show once, however many of its
/// episodes) looked at for Because you watched, until one the profile
/// still sees.
const FINISHED_LOOKED_AT: i64 = 10;
/// How many of the most common genres are looked at for the two shown:
/// the most common, and the rest for the second.
const GENRES_LOOKED_AT: i64 = 5;

/// TMDB's lists, as fetched for the day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoverLists {
    /// Movies and shows trending this week, in TMDB's order.
    pub trending: Vec<NewTitle>,
    /// Popular movies and shows, in TMDB's order.
    pub popular: Vec<NewTitle>,
    /// Films coming to cinemas, with their dates.
    pub upcoming: Vec<NewTitle>,
}

/// What asking TMDB for its lists came to, for [`Catalog::work_out_discover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// The lists, in place of those kept.
    Lists(DiscoverLists),
    /// TMDB failed: those kept stay, asked again in an hour.
    Failed,
    /// There's no TMDB connection to ask: TMDB's lists go, asked for
    /// again in an hour.
    NoTmdb,
    /// They weren't due: those kept stay.
    NotAsked,
}

/// What's due of Discover's daily work ([`Catalog::discover_due`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiscoverDue {
    /// The libraries' lists are due to be worked out again.
    pub work_out: bool,
    /// TMDB's lists are due to be fetched.
    pub fetch: bool,
}

/// What a row of Discover is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiscoverKind {
    /// TMDB's trending this week.
    Trending,
    /// What's like a title the profile finished lately.
    BecauseYouWatched,
    /// New episodes of the shows the profile follows, and films coming to
    /// cinemas.
    ComingSoon,
    /// The libraries' highest rated, not yet watched by the profile.
    HighlyRated,
    /// TMDB's popular movies and shows.
    Popular,
    /// A genre's works here.
    Genre,
    /// A network's shows here.
    Network,
    /// A studio's films here.
    Studio,
}

/// A title in a row of Discover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoverEntry {
    /// A work here the profile sees.
    Work(Uuid),
    /// A title that isn't here, for a profile shown them.
    NotHere(TitleNotHere),
}

/// A row of Discover, as a profile sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoverRow {
    pub kind: DiscoverKind,
    /// A genre's, network's or studio's name; the title Because you
    /// watched is of.
    pub name: Option<String>,
    /// The work Because you watched is of.
    pub work: Option<Uuid>,
    /// Its titles, at least [`DISCOVER_ROW_AT_LEAST`] and at most
    /// [`DISCOVER_ROW_AT_MOST`].
    pub entries: Vec<DiscoverEntry>,
}

/// A title a row may hold, before the profile's Access is applied.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Candidate {
    /// A work here.
    Work(Uuid),
    /// One of TMDB's titles that isn't here: `movie` or `show`, and its id.
    Title(String, String),
}

/// A row before the profile's Access is applied.
struct Pending {
    kind: DiscoverKind,
    name: Option<String>,
    work: Option<Uuid>,
    candidates: Vec<Candidate>,
}

impl Candidate {
    fn work(&self) -> Option<Uuid> {
        if let Self::Work(id) = self { Some(*id) } else { None }
    }
}

impl Pending {
    fn new(kind: DiscoverKind, candidates: Vec<Candidate>) -> Self {
        Self { kind, name: None, work: None, candidates }
    }
}

/// A list kept for the day, read for a visit.
#[derive(Debug, Default)]
struct KeptList {
    name: Option<String>,
    /// Each title, with an upcoming film's date.
    entries: Vec<(Candidate, Option<String>)>,
}

/// The libraries' lists, in the order they're shown.
const LIBRARY_LISTS: [(&str, DiscoverKind); 4] = [
    ("genre_1", DiscoverKind::Genre),
    ("genre_2", DiscoverKind::Genre),
    ("network", DiscoverKind::Network),
    ("studio", DiscoverKind::Studio),
];

type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

/// Writes `titles` as TMDB's `list`, in place of what it held.
async fn write_tmdb_list(tx: &mut Tx, list: &str, titles: &[NewTitle]) -> Result<(), CatalogError> {
    sqlx::query!("INSERT INTO discover_lists (list, name) VALUES (?1, NULL) ON CONFLICT (list) DO NOTHING", list)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("DELETE FROM discover_entries WHERE list = ?1", list).execute(&mut **tx).await?;
    // Each once: a title twice would break the list's order of positions
    // no more than its first does.
    let mut seen = HashSet::new();
    let kept = titles.iter().filter(|t| keepable(t) && seen.insert((t.kind.as_str(), t.tmdb.as_str())));
    for (position, title) in kept.enumerate() {
        let position = i64::try_from(position).unwrap_or(i64::MAX);
        sqlx::query!(
            "INSERT INTO discover_entries (list, position, kind, tmdb, date) VALUES (?1, ?2, ?3, ?4, ?5)",
            list,
            position,
            title.kind,
            title.tmdb,
            title.date
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Writes `works` as the libraries' `list`, of `name`, in place of what it
/// held; with no name, the list goes.
async fn write_library_list(tx: &mut Tx, list: &str, name: Option<&str>, works: &[Uuid]) -> Result<(), CatalogError> {
    sqlx::query!("DELETE FROM discover_lists WHERE list = ?1", list).execute(&mut **tx).await?;
    if works.is_empty() {
        return Ok(());
    }
    sqlx::query!("INSERT INTO discover_lists (list, name) VALUES (?1, ?2)", list, name).execute(&mut **tx).await?;
    for (position, work) in works.iter().enumerate() {
        let position = i64::try_from(position).unwrap_or(i64::MAX);
        sqlx::query!(
            "INSERT INTO discover_entries (list, position, work_id) VALUES (?1, ?2, ?3)",
            list,
            position,
            work
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// How rows of a tag are ordered ([`tagged`]).
#[derive(Clone, Copy)]
enum TagOrder {
    /// The best rated first (by audience rating, then votes, then the
    /// newest), those with fewer votes than Top Rated needs after the
    /// rest, and the unrated last: a genre's.
    Rating,
    /// The newest first: a network's and a studio's.
    Newest,
}

/// The movies and shows here with `tag` of `tag_kind` (`genre`, `studio`),
/// of `kind` (`movie`, `show`, or both for none), in `order`.
async fn tagged(
    tx: &mut Tx,
    tag_kind: &str,
    tag: &str,
    kind: Option<&str>,
    order: TagOrder,
) -> Result<Vec<Uuid>, CatalogError> {
    let by_rating = matches!(order, TagOrder::Rating);
    // Each rating term is NULL for every work, and so orders nothing, when
    // not ordered by rating. Those with too few votes for Top Rated come
    // after the rest, as Highly rated leaves them out.
    Ok(sqlx::query_scalar!(
        r#"SELECT w.id AS "id!: Uuid" FROM work_tags t JOIN works w ON w.id = t.work_id
           WHERE t.kind = ?1 AND t.value = ?2 AND w.kind IN ('movie', 'show') AND (?3 IS NULL OR w.kind = ?3)
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id)
           ORDER BY CASE WHEN ?5 THEN coalesce(w.audience_votes, 0) < ?6 END,
                    CASE WHEN ?5 THEN w.audience_rating IS NULL END,
                    CASE WHEN ?5 THEN w.audience_rating END DESC,
                    CASE WHEN ?5 THEN coalesce(w.audience_votes, 0) END DESC,
                    w.date IS NULL, w.date DESC, w.sort_title, w.id
           LIMIT ?4"#,
        tag_kind,
        tag,
        kind,
        LIBRARY_LIST_AT_MOST,
        by_rating,
        TOP_RATED_VOTES
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// The `count` values of `tag_kind` most movies and shows here (of `kind`,
/// or both for none) have, the most first, with how many have each.
async fn most_tagged(
    tx: &mut Tx,
    tag_kind: &str,
    kind: Option<&str>,
    count: i64,
) -> Result<Vec<(String, i64)>, CatalogError> {
    Ok(sqlx::query!(
        r#"SELECT t.value AS "value!: String", count(*) AS "works!: i64" FROM work_tags t JOIN works w ON w.id = t.work_id
           WHERE t.kind = ?1 AND w.kind IN ('movie', 'show') AND (?2 IS NULL OR w.kind = ?2)
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id)
           GROUP BY t.value ORDER BY count(*) DESC, t.value LIMIT ?3"#,
        tag_kind,
        kind,
        count
    )
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|r| (r.value, r.works))
    .collect())
}

/// How many movies and shows here have both `genre` and each other genre,
/// by the other genre in lower case: genres are told apart without case, as
/// SQLite's NOCASE does.
async fn genre_overlaps(tx: &mut Tx, genre: &str) -> Result<HashMap<String, i64>, CatalogError> {
    Ok(sqlx::query!(
        r#"SELECT o.value AS "value!: String", count(*) AS "works!: i64"
           FROM work_tags t JOIN work_tags o ON o.work_id = t.work_id AND o.kind = 'genre' AND o.value <> t.value
             JOIN works w ON w.id = t.work_id
           WHERE t.kind = 'genre' AND t.value = ?1 AND w.kind IN ('movie', 'show')
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id)
           GROUP BY o.value"#,
        genre
    )
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|r| (r.value.to_ascii_lowercase(), r.works))
    .collect())
}

/// The two genres Discover shows: the one most movies and shows here have,
/// and of the next most common (each with enough to fill a row), the one
/// whose titles it shares the least of, as a share of the candidate's own,
/// the more common on a tie; with none of those, simply the next.
async fn two_genres(tx: &mut Tx) -> Result<Vec<String>, CatalogError> {
    let mut genres = most_tagged(tx, "genre", None, GENRES_LOOKED_AT).await?.into_iter();
    let Some((first, _)) = genres.next() else { return Ok(Vec::new()) };
    let rest: Vec<(String, i64)> = genres.collect();
    let overlaps = genre_overlaps(tx, &first).await?;
    let shared = |genre: &str| overlaps.get(&genre.to_ascii_lowercase()).copied().unwrap_or(0);
    // Shares compared without division: a/b < c/d as a·d < c·b. `min_by`
    // keeps the first of equals: the more common.
    let second = rest
        .iter()
        .filter(|(_, works)| usize::try_from(*works).is_ok_and(|works| works >= DISCOVER_ROW_AT_LEAST))
        .min_by(|(a, a_works), (b, b_works)| {
            (i128::from(shared(a)) * i128::from(*b_works)).cmp(&(i128::from(shared(b)) * i128::from(*a_works)))
        })
        .or(rest.first())
        .map(|(genre, _)| genre.clone());
    Ok(std::iter::once(first).chain(second).collect())
}

/// Works out the libraries' lists: the highest rated (with as many votes
/// as Top Rated needs); two genres ([`two_genres`]), each in
/// [`TagOrder::Rating`]; the network most shows here are from and the
/// studio most films are from, each newest first.
async fn work_out_library_lists(tx: &mut Tx) -> Result<(), CatalogError> {
    let rated = sqlx::query_scalar!(
        r#"SELECT w.id AS "id!: Uuid" FROM works w
           WHERE w.kind IN ('movie', 'show') AND w.audience_rating IS NOT NULL AND w.audience_votes >= ?2
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id)
           ORDER BY w.audience_rating DESC, w.sort_title, w.id LIMIT ?1"#,
        LIBRARY_LIST_AT_MOST,
        TOP_RATED_VOTES
    )
    .fetch_all(&mut **tx)
    .await?;
    write_library_list(tx, "top_rated", None, &rated).await?;
    let genres = two_genres(tx).await?;
    for (at, list) in ["genre_1", "genre_2"].into_iter().enumerate() {
        let genre = genres.get(at);
        let works = match genre {
            Some(genre) => tagged(tx, "genre", genre, None, TagOrder::Rating).await?,
            None => Vec::new(),
        };
        write_library_list(tx, list, genre.map(String::as_str), &works).await?;
    }
    // A show's studios are its networks.
    for (list, kind) in [("network", "show"), ("studio", "movie")] {
        let name = most_tagged(tx, "studio", Some(kind), 1).await?.pop().map(|(name, _)| name);
        let works = match &name {
            Some(name) => tagged(tx, "studio", name, Some(kind), TagOrder::Newest).await?,
            None => Vec::new(),
        };
        write_library_list(tx, list, name.as_deref(), &works).await?;
    }
    Ok(())
}

impl Catalog {
    /// What's due of Discover's daily work: the libraries' lists worked
    /// out a day after they last were, or an hour after while the
    /// libraries' movies and shows come and go (found, matched, moved in,
    /// removed: a new server's libraries filling); TMDB's lists fetched a day after they last were,
    /// or an hour after they last couldn't be. Each a few minutes early, as
    /// the hourly job looks.
    pub async fn discover_due(&self) -> Result<DiscoverDue, CatalogError> {
        let now = self.context.now_ms();
        let state = sqlx::query!(
            r#"WITH here AS (SELECT count(*) AS held, coalesce(max(added_seq), 0) AS added_seq FROM library_works
                             WHERE kind IN ('movie', 'show'))
               SELECT d.worked_out, d.fetched, d.asked,
                      (h.held <> d.held OR h.added_seq > d.added_seq) AS "changed!: bool"
               FROM discover_state d, here h WHERE d.id = 0"#
        )
        .fetch_optional(self.db.read())
        .await?;
        let (worked_out, fetched, asked, changed) =
            state.map(|s| (s.worked_out, s.fetched, s.asked, s.changed)).unwrap_or_default();
        let after = |at: Option<i64>, every: i64| at.is_none_or(|at| at > now || at <= now - (every - SLACK_MS));
        Ok(DiscoverDue {
            work_out: after(worked_out, DISCOVER_EVERY_MS) || (changed && after(worked_out, AN_HOUR_MS)),
            fetch: after(fetched, DISCOVER_EVERY_MS) && after(asked, AN_HOUR_MS),
        })
    }

    /// Works out Discover's lists for the day: TMDB's as `fetched` says
    /// (their titles kept as references, in the server's language), and
    /// the libraries' own when `libraries`.
    pub async fn work_out_discover(&self, fetched: Fetched, libraries: bool) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        match &fetched {
            Fetched::Lists(lists) => {
                for titles in [&lists.trending, &lists.popular, &lists.upcoming] {
                    crate::not_here::keep(&mut tx, titles, now, Kept::Replaced).await?;
                }
                write_tmdb_list(&mut tx, "trending", &lists.trending).await?;
                write_tmdb_list(&mut tx, "popular", &lists.popular).await?;
                write_tmdb_list(&mut tx, "upcoming", &lists.upcoming).await?;
                sqlx::query!("UPDATE discover_state SET fetched = ?1, asked = ?1 WHERE id = 0", now)
                    .execute(&mut *tx)
                    .await?;
            }
            Fetched::Failed => {
                sqlx::query!("UPDATE discover_state SET asked = ?1 WHERE id = 0", now).execute(&mut *tx).await?;
            }
            Fetched::NoTmdb => {
                // Without TMDB there are no TMDB lists, rather than old ones.
                for list in ["trending", "popular", "upcoming"] {
                    write_tmdb_list(&mut tx, list, &[]).await?;
                }
                sqlx::query!("UPDATE discover_state SET asked = ?1 WHERE id = 0", now).execute(&mut *tx).await?;
            }
            Fetched::NotAsked => {}
        }
        if libraries {
            work_out_library_lists(&mut tx).await?;
            sqlx::query!(
                "UPDATE discover_state SET worked_out = ?1, (held, added_seq) =
                     (SELECT count(*), coalesce(max(added_seq), 0) FROM library_works WHERE kind IN ('movie', 'show'))
                 WHERE id = 0",
                now
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Discover's rows for `profile`, as `access` sees them, with titles
    /// that aren't here when it's shown them (`beyond`), in order; none
    /// when fewer than [`DISCOVER_ROWS_AT_LEAST`] have enough to show.
    pub async fn discover(
        &self,
        access: &Access,
        profile: Uuid,
        beyond: bool,
    ) -> Result<Vec<DiscoverRow>, CatalogError> {
        let (mut lists, because) = tokio::try_join!(self.discover_lists(), self.because_you_watched(access, profile))?;
        let mut list = |name: &str| lists.remove(name).unwrap_or_default();
        let (trending, popular, upcoming, rated) =
            (list("trending"), list("popular"), list("upcoming"), list("top_rated"));
        let libraries: Vec<(DiscoverKind, KeptList)> =
            LIBRARY_LISTS.iter().map(|(name, kind)| (*kind, list(name))).collect();
        let coming = self.coming_soon(profile, upcoming).await?;

        let titles = |list: KeptList| list.entries.into_iter().map(|(c, _)| c).collect::<Vec<_>>();
        let trending = Pending::new(DiscoverKind::Trending, titles(trending));
        let popular = Pending::new(DiscoverKind::Popular, titles(popular));
        let because = because.map(|(work, name, candidates)| Pending {
            kind: DiscoverKind::BecauseYouWatched,
            name: Some(name),
            work: Some(work),
            candidates,
        });
        let coming = Pending::new(DiscoverKind::ComingSoon, coming);
        let rated = titles(rated);
        let rated_ids: Vec<Uuid> = rated.iter().filter_map(Candidate::work).collect();
        let watched = self.seen_by(access, profile, &rated_ids).await?;
        let rated = rated.into_iter().filter(|c| c.work().is_none_or(|id| !watched.contains(&id))).collect();
        let rated = Pending::new(DiscoverKind::HighlyRated, rated);
        let libraries = libraries
            .into_iter()
            .map(|(kind, list)| Pending { name: list.name.clone(), ..Pending::new(kind, titles(list)) });
        // TMDB's rows lead where they hold titles that aren't here; with
        // only what's here, the libraries' own lead, and TMDB's, cut to
        // what's here, come last.
        let mut rows: Vec<Pending> = Vec::new();
        if beyond {
            rows.push(trending);
            rows.extend(because);
            rows.push(coming);
            rows.push(rated);
            rows.push(popular);
            rows.extend(libraries);
        } else {
            rows.extend(because);
            rows.push(rated);
            rows.push(coming);
            rows.extend(libraries);
            rows.push(trending);
            rows.push(popular);
        }
        // Everything the rows name, checked at once.
        let works: Vec<Uuid> = rows
            .iter()
            .flat_map(|row| &row.candidates)
            .filter_map(Candidate::work)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        // Seen, and still in a library: a library taken away leaves its
        // works in the lists kept until they're next worked out.
        let (seen, here) = tokio::try_join!(self.sees_all(access, &works), self.in_libraries(&works))?;
        let seen: HashSet<Uuid> = seen.intersection(&here).copied().collect();
        let mut not_here: HashMap<(String, String), TitleNotHere> = HashMap::new();
        if beyond {
            let keys: Vec<(&str, &str)> = rows
                .iter()
                .flat_map(|row| &row.candidates)
                .filter_map(|c| {
                    if let Candidate::Title(kind, tmdb) = c { Some((kind.as_str(), tmdb.as_str())) } else { None }
                })
                .collect();
            for title in self.titles_not_here(&keys).await? {
                not_here.insert((title.kind.clone(), title.tmdb.clone()), title);
            }
        }
        // A title in the first line of a row shown above moves to the end
        // of this one, so rows lead with titles of their own where they
        // have them; every row keeps its titles, so no row and no page
        // goes for it. Coming soon keeps its order, soonest first.
        let mut led: HashSet<Candidate> = HashSet::new();
        let mut shown: Vec<DiscoverRow> = Vec::new();
        for Pending { kind, name, work, candidates } in rows {
            let mut once = HashSet::new();
            let mut kept: Vec<(Candidate, DiscoverEntry)> = candidates
                .into_iter()
                .filter(|c| once.insert(c.clone()))
                .filter_map(|c| match c {
                    Candidate::Work(id) => seen.contains(&id).then_some((c, DiscoverEntry::Work(id))),
                    Candidate::Title(kind, tmdb) => {
                        let key = (kind, tmdb);
                        let title = not_here.get(&key).cloned()?;
                        Some((Candidate::Title(key.0, key.1), DiscoverEntry::NotHere(title)))
                    }
                })
                .take(DISCOVER_ROW_AT_MOST)
                .collect();
            if kept.len() < DISCOVER_ROW_AT_LEAST {
                continue;
            }
            if kind != DiscoverKind::ComingSoon {
                // Stable: those not led with above first, each in the row's order.
                kept.sort_by_key(|(c, _)| led.contains(c));
            }
            led.extend(kept.iter().take(DISCOVER_ROW_AT_LEAST).map(|(c, _)| c.clone()));
            let entries = kept.into_iter().map(|(_, e)| e).collect();
            shown.push(DiscoverRow { kind, name, work, entries });
        }
        Ok(if shown.len() >= DISCOVER_ROWS_AT_LEAST { shown } else { Vec::new() })
    }

    /// The lists kept for the day, by name: TMDB's titles matched to works
    /// here by their ids first.
    async fn discover_lists(&self) -> Result<HashMap<String, KeptList>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT e.list AS "list!: String", l.name AS "name?: String", e.kind AS "kind?: String",
                      e.tmdb AS "tmdb?: String", e.date AS "date?: String",
                      coalesce(e.work_id, (SELECT i.work_id FROM work_ids i
                                           WHERE i.provider = 'tmdb' AND i.kind = e.kind AND i.value = e.tmdb))
                          AS "work?: Uuid"
               FROM discover_entries e JOIN discover_lists l ON l.list = e.list
               ORDER BY e.list, e.position"#
        )
        .fetch_all(self.db.read())
        .await?;
        let mut lists: HashMap<String, KeptList> = HashMap::new();
        for row in rows {
            let list = lists.entry(row.list).or_default();
            list.name = row.name;
            let candidate = match (row.work, row.kind, row.tmdb) {
                (Some(work), ..) => Candidate::Work(work),
                (None, Some(kind), Some(tmdb)) => Candidate::Title(kind, tmdb),
                _ => continue,
            };
            list.entries.push((candidate, row.date));
        }
        Ok(lists)
    }

    /// Those of `works` with a place in a library.
    async fn in_libraries(&self, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        if works.is_empty() {
            return Ok(HashSet::new());
        }
        let ids = crate::ids_json(works);
        let here = sqlx::query_scalar!(
            r#"SELECT DISTINCT v.work_id AS "id!: Uuid" FROM library_works v
               WHERE v.work_id IN (SELECT unhex(value) FROM json_each(?1))"#,
            ids
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(here.into_iter().collect())
    }

    /// Those of `works` `profile` has seen: a movie marked watched, a show
    /// it has started, as the Watch status filter has it (`access` counting
    /// a show's episodes).
    async fn seen_by(&self, access: &Access, profile: Uuid, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        if works.is_empty() {
            return Ok(HashSet::new());
        }
        let ids = crate::ids_json(works);
        let movies = sqlx::query_scalar!(
            r#"SELECT s.work_id AS "id!: Uuid" FROM work_states s
               WHERE s.profile_id = ?2 AND s.watched AND s.work_id IN (SELECT unhex(value) FROM json_each(?1))"#,
            ids,
            profile
        )
        .fetch_all(self.db.read())
        .await?;
        let shows = self.show_watch(access, profile, works).await?;
        let started = shows.into_iter().filter(|(_, w)| w.status() != WatchStatus::NotStarted).map(|(id, _)| id);
        Ok(movies.into_iter().chain(started).collect())
    }

    /// Because you watched: the movie or show `profile` finished most
    /// lately (an episode, for a show), in the last 60 days, that `access`
    /// still sees; its title, and what's like it: TMDB's recommendations
    /// in its order (those here as works), then the rest of what More like
    /// this ranks.
    async fn because_you_watched(
        &self,
        access: &Access,
        profile: Uuid,
    ) -> Result<Option<(Uuid, String, Vec<Candidate>)>, CatalogError> {
        let since = self.context.now_ms() - LATELY_MS;
        // Each title once (a show by its latest episode), so one show's
        // episodes don't crowd out the rest.
        let finished = sqlx::query_scalar!(
            r#"SELECT CASE w.kind WHEN 'episode' THEN w.root_id ELSE w.id END AS "work!: Uuid"
               FROM work_states s JOIN works w ON w.id = s.work_id
               WHERE s.profile_id = ?1 AND s.watched AND s.last_watched >= ?2 AND w.kind IN ('movie', 'episode')
               GROUP BY 1 ORDER BY max(s.last_watched) DESC LIMIT ?3"#,
            profile,
            since,
            FINISHED_LOOKED_AT
        )
        .fetch_all(self.db.read())
        .await?;
        let seen = self.sees_all(access, &finished).await?;
        let Some(work) = finished.into_iter().find(|w| seen.contains(w)) else { return Ok(None) };
        let source = sqlx::query!(
            r#"SELECT w.title AS "title!: String", w.kind AS "kind!: String"
               FROM works w WHERE w.id = ?1 AND w.kind IN ('movie', 'show')"#,
            work
        )
        .fetch_optional(self.db.read())
        .await?;
        let Some(source) = source else { return Ok(None) };
        let mut candidates = Vec::new();
        let here = sqlx::query!(
            r#"SELECT r.value AS "value!: String", i.work_id AS "work?: Uuid" FROM work_related r
               LEFT JOIN work_ids i ON i.provider = 'tmdb' AND i.kind = ?2 AND i.value = r.value
               WHERE r.work_id = ?1 AND r.list = 'recommended' AND r.provider = 'tmdb' ORDER BY r.position"#,
            work,
            source.kind
        )
        .fetch_all(self.db.read())
        .await?;
        for row in here {
            candidates.push(match row.work {
                Some(id) if id != work => Candidate::Work(id),
                Some(_) => continue,
                None => Candidate::Title(source.kind.clone(), row.value),
            });
        }
        let at_most = u32::try_from(DISCOVER_ROW_AT_MOST).unwrap_or(u32::MAX);
        for like in self.works_like(access, work, at_most, BoxSetFilms::First).await? {
            candidates.push(Candidate::Work(like.id));
        }
        Ok(Some((work, source.title, candidates)))
    }

    /// Coming soon: the next episode of each show `profile` follows
    /// (automation.md#following) airing today or in the next 90 days, by
    /// the server's time zone, and the films TMDB says are coming to
    /// cinemas (`upcoming`), soonest first.
    async fn coming_soon(&self, profile: Uuid, upcoming: KeptList) -> Result<Vec<Candidate>, CatalogError> {
        let now = self.context.now_ms();
        let today_days = self.context.zone().day_at(now);
        let (today, until) = (context::time::date(today_days), context::time::date(today_days + COMING_DAYS));
        let since = now - LATELY_MS;
        let shows = sqlx::query!(
            r#"WITH followed AS (
                 SELECT s.work_id AS show FROM work_states s JOIN works w ON w.id = s.work_id AND w.kind = 'show'
                 WHERE s.profile_id = ?1 AND (s.following = 1 OR (s.following IS NULL AND s.listed IS NOT NULL))
                 UNION
                 SELECT e.root_id FROM work_states s JOIN works e ON e.id = s.work_id AND e.kind = 'episode'
                 WHERE s.profile_id = ?1 AND s.last_watched >= ?2
                   AND NOT EXISTS (SELECT 1 FROM work_states f WHERE f.profile_id = ?1 AND f.work_id = e.root_id
                                   AND f.following = 0)
               )
               SELECT f.show AS "show!: Uuid",
                      (SELECT min(e.date) FROM works e WHERE e.root_id = f.show AND e.kind = 'episode'
                       AND e.date >= ?3 AND e.date <= ?4) AS "next?: String"
               FROM followed f"#,
            profile,
            since,
            today,
            until
        )
        .fetch_all(self.db.read())
        .await?;
        let mut dated: Vec<(String, Candidate)> =
            shows.into_iter().filter_map(|s| Some((s.next?, Candidate::Work(s.show)))).collect();
        dated.extend(upcoming.entries.into_iter().filter_map(|(c, date)| {
            date.filter(|d| d.as_str() >= today.as_str() && d.as_str() <= until.as_str()).map(|d| (d, c))
        }));
        // Soonest first; on one day, as they came.
        dated.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(dated.into_iter().map(|(_, c)| c).collect())
    }
}
