//! Home's Because you watched and Coming soon
//! (catalog.md#because-you-watched-and-coming-soon): two rows about what's
//! here, the profile's own, worked out on each visit from what's kept (a
//! work's TMDB lists come with its refresh), so Home never waits for TMDB.
//! Neither ever holds a title that isn't here.

use std::collections::HashSet;

use uuid::Uuid;

use crate::{Access, BoxSetFilms, Catalog, CatalogError, WatchStatus};

/// The most titles either row holds.
pub(crate) const HOME_ROW_AT_MOST: usize = 20;
/// How lately a title was finished to be Because you watched's, and an
/// episode watched to follow its show (automation.md#following): 60 days.
const LATELY_MS: i64 = 60 * 24 * 60 * 60 * 1000;
/// How far ahead Coming soon looks, in days.
const COMING_DAYS: i64 = 90;
/// The most titles finished lately (a show once, however many of its
/// episodes) looked at for Because you watched, until one the profile
/// still sees.
const FINISHED_LOOKED_AT: i64 = 10;
/// How many arrivals Home's carousel shows, which Because you watched
/// leaves out.
pub const CAROUSEL_AT_MOST: u32 = 6;
/// How many of More like this's ranked works Because you watched asks
/// for: enough to fill the row once what's watched, the carousel's and
/// what can't play are left out.
const LIKE_LOOKED_AT: u32 = 60;

/// Because you watched, for a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BecauseYouWatched {
    /// The movie or show it's from.
    pub work: Uuid,
    /// Its title, which names the row.
    pub title: String,
    /// What's here like it the profile sees and hasn't watched: TMDB's
    /// recommendations here, in TMDB's order, then the rest of what More
    /// like this ranks, each once, at most 20; none
    /// Home's carousel of arrivals shows, or that can't play now.
    pub works: Vec<Uuid>,
}

/// An episode on Coming soon.
#[derive(Debug, Clone, PartialEq)]
pub struct ComingEpisode {
    pub episode: Uuid,
    pub show: Uuid,
    /// Its season's number, and its number in it, as aired.
    pub season: Option<i64>,
    pub number: Option<i64>,
    pub title: String,
    /// When it airs: `YYYY-MM-DD`.
    pub airs: String,
}

impl Catalog {
    /// Because you watched for `profile`: of the 10 movies or shows it
    /// finished last in the last 60 days (a show once, by its latest
    /// episode), the most recent `access` still sees; and what's like it
    /// ([`BecauseYouWatched::works`]). None with nothing finished lately,
    /// or nothing like it to show.
    pub async fn because_you_watched(
        &self,
        access: &Access,
        profile: Uuid,
    ) -> Result<Option<BecauseYouWatched>, CatalogError> {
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
        // A title still here for it: seen, with a copy in a library it sees.
        let here = self.work_summaries(access, &finished).await?;
        let Some(work) = finished.into_iter().find(|w| here.get(w).is_some_and(|s| s.copies > 0)) else {
            return Ok(None);
        };
        let Some(title) = sqlx::query_scalar!(
            r#"SELECT title AS "title!: String" FROM works WHERE id = ?1 AND kind IN ('movie', 'show')"#,
            work
        )
        .fetch_optional(self.db.read())
        .await?
        else {
            return Ok(None);
        };
        // TMDB's recommendations that are works here, in its order.
        let mut works: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT i.work_id AS "work!: Uuid" FROM works w
               JOIN work_related r ON r.work_id = w.id AND r.list = 'recommended' AND r.provider = 'tmdb'
               JOIN work_ids i ON i.provider = 'tmdb' AND i.kind = w.kind AND i.value = r.value
               WHERE w.id = ?1 ORDER BY r.position"#,
            work
        )
        .fetch_all(self.db.read())
        .await?;
        let like = self.works_like(access, work, LIKE_LOOKED_AT, BoxSetFilms::First).await?;
        works.extend(like.into_iter().map(|w| w.id));
        let mut once = HashSet::from([work]);
        works.retain(|w| once.insert(*w));
        let (summaries, watched, arrivals) = tokio::try_join!(
            self.work_summaries(access, &works),
            self.seen_by(access, profile, &works),
            self.home_arrivals(access, CAROUSEL_AT_MOST)
        )?;
        let carousel: HashSet<Uuid> = arrivals.into_iter().map(|a| a.work).collect();
        // Seen, here and playing now (a copy it may play), not watched,
        // and not on the carousel above.
        works.retain(|w| {
            summaries.get(w).is_some_and(|s| s.reachable > 0) && !watched.contains(w) && !carousel.contains(w)
        });
        works.truncate(HOME_ROW_AT_MOST);
        if works.is_empty() {
            return Ok(None);
        }
        Ok(Some(BecauseYouWatched { work, title, works }))
    }

    /// Coming soon for `profile`: the next episode of each show it follows
    /// (automation.md#following) that `access` sees, airing today or in
    /// the next 90 days by the server's time zone, the soonest first, a
    /// show once, at most 20.
    pub async fn coming_soon(&self, access: &Access, profile: Uuid) -> Result<Vec<ComingEpisode>, CatalogError> {
        let now = self.context.now_ms();
        let today_days = self.context.zone().day_at(now);
        let (today, until) = (context::time::date(today_days), context::time::date(today_days + COMING_DAYS));
        let since = now - LATELY_MS;
        let rows = sqlx::query!(
            r#"WITH followed AS (
                 SELECT s.work_id AS show FROM work_states s JOIN works w ON w.id = s.work_id AND w.kind = 'show'
                 WHERE s.profile_id = ?1 AND (s.following = 1 OR (s.following IS NULL AND s.listed IS NOT NULL))
                 UNION
                 SELECT e.root_id FROM work_states s JOIN works e ON e.id = s.work_id AND e.kind = 'episode'
                 WHERE s.profile_id = ?1 AND s.last_watched >= ?2
                   AND NOT EXISTS (SELECT 1 FROM work_states f WHERE f.profile_id = ?1 AND f.work_id = e.root_id
                                   AND f.following = 0)
               ),
               coming AS (
                 SELECT f.show, e.id AS episode, e.title, e.date,
                        coalesce(n.season, s."index") AS season, coalesce(n.number, e."index") AS number,
                        row_number() OVER (PARTITION BY f.show
                                           ORDER BY e.date, coalesce(n.season, s."index"),
                                                    coalesce(n.number, e."index"), e.id) AS nth
                 FROM followed f JOIN works e ON e.root_id = f.show AND e.kind = 'episode'
                   LEFT JOIN episode_numbers n ON n.work_id = e.id AND n."order" = 'aired'
                   LEFT JOIN works s ON s.id = e.parent_id AND s.kind = 'season'
                 WHERE e.date >= ?3 AND e.date <= ?4
               )
               SELECT show AS "show!: Uuid", episode AS "episode!: Uuid", title AS "title!: String",
                      date AS "date!: String", season AS "season?: i64", CASE WHEN number = CAST(number AS INTEGER) THEN CAST(number AS INTEGER) END AS "number?: i64"
               FROM coming ORDER BY show, nth"#,
            profile,
            since,
            today,
            until
        )
        .fetch_all(self.db.read())
        .await?;
        // Every coming episode of each show, in order: the first the
        // profile's limits let through is the show's.
        let mut shows: Vec<Uuid> = rows.iter().map(|r| r.show).collect();
        shows.dedup();
        let episodes: Vec<Uuid> = rows.iter().map(|r| r.episode).collect();
        // The show in a library it sees, and the episode itself let through
        // by its limits (a rule may hide a show's seasons and not the
        // show); by its limits alone, as an episode yet to come has no place
        // in a library.
        let limits = Access::new(None, access.rules().to_vec());
        let (here, seen) = tokio::try_join!(self.followed_here(access, &shows), self.sees_all(&limits, &episodes))?;
        let mut first = HashSet::new();
        let mut rows: Vec<_> = rows
            .into_iter()
            .filter(|r| here.contains(&r.show) && seen.contains(&r.episode) && first.insert(r.show))
            .collect();
        rows.sort_by(|a, b| (&a.date, a.show).cmp(&(&b.date, b.show)));
        Ok(rows
            .into_iter()
            .take(HOME_ROW_AT_MOST)
            .map(|r| ComingEpisode {
                episode: r.episode,
                show: r.show,
                season: r.season,
                number: r.number,
                title: r.title,
                airs: r.date,
            })
            .collect())
    }

    /// Those of `works` `access` sees that are in a library it sees,
    /// copies or none: a show followed before its first episode is here
    /// is on Coming soon (catalog.md#because-you-watched-and-coming-soon).
    async fn followed_here(&self, access: &Access, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        if works.is_empty() {
            return Ok(HashSet::new());
        }
        let (ids, libraries) = (crate::ids_json(works), access.libraries_json());
        let in_libraries = async {
            sqlx::query_scalar!(
                r#"SELECT DISTINCT v.work_id AS "id!: Uuid" FROM library_works v
                   WHERE v.work_id IN (SELECT unhex(value) FROM json_each(?1))
                     AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2)))"#,
                ids,
                libraries
            )
            .fetch_all(self.db.read())
            .await
            .map_err(CatalogError::from)
        };
        let (seen, here) = tokio::try_join!(self.sees_all(access, works), in_libraries)?;
        Ok(here.into_iter().filter(|w| seen.contains(w)).collect())
    }

    /// Those of `works` `profile` has seen: a movie marked watched, a show
    /// it has started, as the Watch status filter has it (`access` counting
    /// a show's episodes).
    async fn seen_by(&self, access: &Access, profile: Uuid, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        if works.is_empty() {
            return Ok(HashSet::new());
        }
        let (movies, shows) =
            tokio::try_join!(self.watched_of(profile, works), self.show_watch(access, profile, works))?;
        let started = shows.into_iter().filter(|(_, w)| w.status() != WatchStatus::NotStarted).map(|(id, _)| id);
        Ok(movies.into_iter().chain(started).collect())
    }
}
