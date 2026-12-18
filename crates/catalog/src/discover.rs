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

use crate::not_here::{Kept, NewTitle, TitleNotHere};
use crate::{Access, BoxSetFilms, Catalog, CatalogError};

/// The fewest titles a row shows: one line of posters.
pub const DISCOVER_ROW_AT_LEAST: usize = 6;
/// The fewest rows Discover shows; with fewer, it leaves the profile's
/// navigation.
pub const DISCOVER_ROWS_AT_LEAST: usize = 3;
/// The most titles a row shows.
pub const DISCOVER_ROW_AT_MOST: usize = 20;

/// How often the rows are worked out, and TMDB's lists fetched: a day.
pub const DISCOVER_EVERY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long after TMDB's lists couldn't be fetched they're asked for
/// again: an hour, so a visit doesn't ask each time TMDB is down.
const ASKED_AGAIN_MS: i64 = 60 * 60 * 1000;
/// The most works each of the libraries' lists keeps, so enough are left
/// once a profile's Access and what it watched are applied.
const LIBRARY_LIST_AT_MOST: i64 = 200;
/// How lately a title was finished to be Because you watched's, and an
/// episode watched to follow its show (automation.md#following): 60 days.
const LATELY_MS: i64 = 60 * 24 * 60 * 60 * 1000;
/// How far ahead Coming soon looks, in days.
const COMING_DAYS: i64 = 90;
/// The most titles finished lately looked at for Because you watched,
/// until one the profile still sees.
const FINISHED_LOOKED_AT: i64 = 10;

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
    /// TMDB couldn't be asked, or failed: those kept stay, asked again in
    /// an hour.
    Failed,
    /// They weren't due: those kept stay.
    NotAsked,
}

/// What's due of Discover's daily work ([`Catalog::discover_due`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiscoverDue {
    /// The rows were never worked out: a visit waits for them.
    pub never: bool,
    /// The rows are due to be worked out again.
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
    Because,
    /// New episodes of the shows the profile follows, and films coming to
    /// cinemas.
    Coming,
    /// The libraries' highest rated, not yet watched by the profile.
    TopRated,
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
    let mut seen = HashSet::new();
    let kept = titles
        .iter()
        .filter(|t| matches!(t.kind.as_str(), "movie" | "show") && !t.tmdb.is_empty())
        .filter(|t| seen.insert((t.kind.clone(), t.tmdb.clone())));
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

/// The movies and shows here with `tag` of `tag_kind` (`genre`, `studio`),
/// of `kind` (`movie`, `show`, or both for none), the newest first.
async fn tagged(tx: &mut Tx, tag_kind: &str, tag: &str, kind: Option<&str>) -> Result<Vec<Uuid>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT w.id AS "id!: Uuid" FROM work_tags t JOIN works w ON w.id = t.work_id
           WHERE t.kind = ?1 AND t.value = ?2 AND w.kind IN ('movie', 'show') AND (?3 IS NULL OR w.kind = ?3)
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id)
           ORDER BY w.date IS NULL, w.date DESC, w.sort_title, w.id LIMIT ?4"#,
        tag_kind,
        tag,
        kind,
        LIBRARY_LIST_AT_MOST
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// The `count` values of `tag_kind` most movies and shows here (of `kind`,
/// or both for none) have, the most first.
async fn most_tagged(tx: &mut Tx, tag_kind: &str, kind: Option<&str>, count: i64) -> Result<Vec<String>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT t.value AS "value!: String" FROM work_tags t JOIN works w ON w.id = t.work_id
           WHERE t.kind = ?1 AND w.kind IN ('movie', 'show') AND (?2 IS NULL OR w.kind = ?2)
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id)
           GROUP BY t.value ORDER BY count(*) DESC, t.value LIMIT ?3"#,
        tag_kind,
        kind,
        count
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Works out the libraries' lists: the highest rated (with at least 100
/// votes, as Top Rated), the two genres most works here have, the network
/// most shows here are from and the studio most films are from, each
/// newest first.
async fn work_out_library_lists(tx: &mut Tx) -> Result<(), CatalogError> {
    let rated = sqlx::query_scalar!(
        r#"SELECT w.id AS "id!: Uuid" FROM works w
           WHERE w.kind IN ('movie', 'show') AND w.audience_rating IS NOT NULL AND w.audience_votes >= 100
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id)
           ORDER BY w.audience_rating DESC, w.sort_title, w.id LIMIT ?1"#,
        LIBRARY_LIST_AT_MOST
    )
    .fetch_all(&mut **tx)
    .await?;
    write_library_list(tx, "top_rated", None, &rated).await?;
    let genres = most_tagged(tx, "genre", None, 2).await?;
    for (at, list) in ["genre_1", "genre_2"].into_iter().enumerate() {
        let genre = genres.get(at);
        let works = match genre {
            Some(genre) => tagged(tx, "genre", genre, None).await?,
            None => Vec::new(),
        };
        write_library_list(tx, list, genre.map(String::as_str), &works).await?;
    }
    // A show's studios are its networks.
    for (list, kind) in [("network", "show"), ("studio", "movie")] {
        let name = most_tagged(tx, "studio", Some(kind), 1).await?.pop();
        let works = match &name {
            Some(name) => tagged(tx, "studio", name, Some(kind)).await?,
            None => Vec::new(),
        };
        write_library_list(tx, list, name.as_deref(), &works).await?;
    }
    Ok(())
}

impl Catalog {
    /// What's due of Discover's daily work: the rows worked out a day
    /// after they last were, and TMDB's lists fetched a day after they
    /// last were, or an hour after they last couldn't be.
    pub async fn discover_due(&self) -> Result<DiscoverDue, CatalogError> {
        let now = self.context.now_ms();
        let state = sqlx::query!("SELECT worked_out, fetched, asked FROM discover_state WHERE id = 0")
            .fetch_optional(self.db.read())
            .await?;
        let (worked_out, fetched, asked) = state.map(|s| (s.worked_out, s.fetched, s.asked)).unwrap_or_default();
        let after = |at: Option<i64>, every: i64| at.is_none_or(|at| at > now || at <= now - every);
        Ok(DiscoverDue {
            never: worked_out.is_none(),
            work_out: after(worked_out, DISCOVER_EVERY_MS),
            fetch: after(fetched, DISCOVER_EVERY_MS) && after(asked, ASKED_AGAIN_MS),
        })
    }

    /// Works out Discover's lists for the day: TMDB's as `fetched` says
    /// (their titles kept as references, in the server's language), and
    /// the libraries' own.
    pub async fn work_out_discover(&self, fetched: Fetched) -> Result<(), CatalogError> {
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
            Fetched::NotAsked => {}
        }
        work_out_library_lists(&mut tx).await?;
        sqlx::query!("UPDATE discover_state SET worked_out = ?1 WHERE id = 0", now).execute(&mut *tx).await?;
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
        let mut lists = self.discover_lists().await?;
        let mut list = |name: &str| lists.remove(name).unwrap_or_default();
        let (trending, popular, upcoming, rated) =
            (list("trending"), list("popular"), list("upcoming"), list("top_rated"));
        let libraries: Vec<(DiscoverKind, KeptList)> =
            LIBRARY_LISTS.iter().map(|(name, kind)| (*kind, list(name))).collect();
        let because = self.because_you_watched(access, profile).await?;
        let coming = self.coming_soon(profile, upcoming).await?;

        let titles = |list: KeptList| list.entries.into_iter().map(|(c, _)| c).collect::<Vec<_>>();
        let trending = Pending::new(DiscoverKind::Trending, titles(trending));
        let popular = Pending::new(DiscoverKind::Popular, titles(popular));
        let because = because.map(|(work, name, candidates)| Pending {
            kind: DiscoverKind::Because,
            name: Some(name),
            work: Some(work),
            candidates,
        });
        let coming = Pending::new(DiscoverKind::Coming, coming);
        let rated_ids: Vec<Uuid> = rated
            .entries
            .iter()
            .filter_map(|(c, _)| if let Candidate::Work(id) = c { Some(*id) } else { None })
            .collect();
        let watched = self.seen_by(profile, &rated_ids).await?;
        let rated = rated
            .entries
            .into_iter()
            .map(|(c, _)| c)
            .filter(|c| !matches!(c, Candidate::Work(id) if watched.contains(id)));
        let rated = Pending::new(DiscoverKind::TopRated, rated.collect());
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
            .filter_map(|c| if let Candidate::Work(id) = c { Some(*id) } else { None })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let seen = self.sees_all(access, &works).await?;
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
        let shown: Vec<DiscoverRow> = rows
            .into_iter()
            .filter_map(|Pending { kind, name, work, candidates }| {
                let mut once = HashSet::new();
                let entries: Vec<DiscoverEntry> = candidates
                    .into_iter()
                    .filter(|c| once.insert(c.clone()))
                    .filter_map(|c| match c {
                        Candidate::Work(id) => seen.contains(&id).then_some(DiscoverEntry::Work(id)),
                        Candidate::Title(kind, tmdb) => {
                            not_here.get(&(kind, tmdb)).cloned().map(DiscoverEntry::NotHere)
                        }
                    })
                    .take(DISCOVER_ROW_AT_MOST)
                    .collect();
                (entries.len() >= DISCOVER_ROW_AT_LEAST).then_some(DiscoverRow { kind, name, work, entries })
            })
            .collect();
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

    /// Those of `works` `profile` has seen: a movie marked watched, a show
    /// with an episode watched.
    async fn seen_by(&self, profile: Uuid, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        if works.is_empty() {
            return Ok(HashSet::new());
        }
        let ids = crate::ids_json(works);
        let seen = sqlx::query_scalar!(
            r#"SELECT w.id AS "id!: Uuid" FROM works w
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (EXISTS (SELECT 1 FROM work_states s WHERE s.profile_id = ?2 AND s.work_id = w.id AND s.watched)
                      OR (w.kind = 'show'
                          AND EXISTS (SELECT 1 FROM works e JOIN work_states s ON s.work_id = e.id AND s.profile_id = ?2
                                      WHERE e.root_id = w.id AND e.kind = 'episode' AND s.watched)))"#,
            ids,
            profile
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(seen.into_iter().collect())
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
        let finished = sqlx::query_scalar!(
            r#"SELECT CASE w.kind WHEN 'episode' THEN w.root_id ELSE w.id END AS "work!: Uuid"
               FROM work_states s JOIN works w ON w.id = s.work_id
               WHERE s.profile_id = ?1 AND s.watched AND s.last_watched >= ?2 AND w.kind IN ('movie', 'episode')
               ORDER BY s.last_watched DESC LIMIT ?3"#,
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
    /// (automation.md#following) airing in the next 90 days, and the films
    /// TMDB says are coming to cinemas (`upcoming`), soonest first.
    async fn coming_soon(&self, profile: Uuid, upcoming: KeptList) -> Result<Vec<Candidate>, CatalogError> {
        let now = self.context.now_ms();
        let today_days = now.div_euclid(24 * 60 * 60 * 1000);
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
                       AND e.date > ?3 AND e.date <= ?4) AS "next?: String"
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
            date.filter(|d| d.as_str() > today.as_str() && d.as_str() <= until.as_str()).map(|d| (d, c))
        }));
        // Soonest first; on one day, as they came.
        dated.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(dated.into_iter().map(|(_, c)| c).collect())
    }
}
