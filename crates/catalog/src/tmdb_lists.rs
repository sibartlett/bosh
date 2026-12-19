//! TMDB's lists and Requests' rows (catalog.md#requests-rows): rows of
//! titles that aren't here, to request, for a profile that may request
//! them.
//!
//! TMDB's three lists (trending this week, popular, coming to cinemas)
//! are fetched once a day for the server and kept by TMDB's ids
//! ([`Catalog::keep_tmdb_lists`]). On every visit ([`Catalog::requests_rows`])
//! they're read with More like what you requested, every title the server
//! has (a requested one included: it's a work) is left out, as is any of a
//! kind no library takes requests for, and the rows are counted after
//! that: a row needs [`REQUESTS_ROW_AT_LEAST`] titles. A row's See all
//! ([`Catalog::requests_list`]) is its whole list by the same rules, in
//! the list's own order.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::not_here::{Kept, NewTitle, TitleNotHere, keepable};
use crate::{Catalog, CatalogError};

/// The fewest titles a row shows: one line of posters.
pub const REQUESTS_ROW_AT_LEAST: usize = 6;
/// The most titles a row shows.
pub const REQUESTS_ROW_AT_MOST: usize = 20;
/// The most titles a row's See all shows: TMDB's lists are kept to their
/// first 100 titles (popular movies and shows 100 each).
pub const REQUESTS_LIST_AT_MOST: usize = 100;
/// The most titles More like what you requested's See all shows.
pub const LIKE_REQUESTED_AT_MOST: usize = 60;
/// The most titles a list of TMDB's is kept with, whatever it's given:
/// Popular, its movies and shows in turn, holds 100 of each.
const LIST_KEPT_AT_MOST: usize = 2 * REQUESTS_LIST_AT_MOST;

/// How often TMDB's lists are fetched: a day.
pub const TMDB_LISTS_EVERY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long after TMDB's lists couldn't be fetched they're asked for
/// again: an hour.
const AN_HOUR_MS: i64 = 60 * 60 * 1000;
/// How early what's due is taken as due: the job looks each hour, and what
/// it last did was stamped a little after it started.
const SLACK_MS: i64 = 5 * 60 * 1000;
/// How many of the profile's latest requests More like what you requested
/// takes its titles from.
const LIKE_REQUESTED_FROM: i64 = 5;

/// TMDB's lists, as fetched for the day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TmdbLists {
    /// Movies and shows trending this week, in TMDB's order.
    pub trending: Vec<NewTitle>,
    /// Popular movies and shows, in TMDB's order.
    pub popular: Vec<NewTitle>,
    /// Films coming to cinemas, with their dates.
    pub upcoming: Vec<NewTitle>,
}

/// What asking TMDB for its lists came to, for [`Catalog::keep_tmdb_lists`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// The lists, in place of those kept.
    Lists(TmdbLists),
    /// TMDB failed: those kept stay, asked again in an hour.
    Failed,
    /// There's no TMDB connection to ask: the lists go, asked for again
    /// in an hour.
    NoTmdb,
}

/// What a row of Requests is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RequestsRowKind {
    /// TMDB's trending this week.
    Trending,
    /// TMDB's popular movies and shows made in the server's language.
    Popular,
    /// Films coming to cinemas in the server's country, the soonest first.
    Cinemas,
    /// TMDB's recommendations for the profile's latest requests.
    LikeRequested,
}

/// A title in a row of Requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestsRowTitle {
    pub title: TitleNotHere,
    /// When it's out, on Coming to cinemas: `YYYY-MM-DD`.
    pub out: Option<String>,
}

/// A row of Requests, as a profile sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestsRow {
    pub kind: RequestsRowKind,
    /// Its titles, at least [`REQUESTS_ROW_AT_LEAST`] and at most
    /// [`REQUESTS_ROW_AT_MOST`].
    pub titles: Vec<RequestsRowTitle>,
    /// Whether its list holds more than the row shows: its See all is
    /// offered only then.
    pub more: bool,
}

/// A title a row may hold: `movie` or `show`, and TMDB's id.
type Key = (String, String);

type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

/// Writes `titles` as TMDB's `list`, in place of what it held.
async fn write_list(tx: &mut Tx, list: &str, titles: &[NewTitle]) -> Result<(), CatalogError> {
    sqlx::query!("DELETE FROM tmdb_list_entries WHERE list = ?1", list).execute(&mut **tx).await?;
    // Each once: a title twice would break the list's order of positions
    // no more than its first does.
    let mut seen = HashSet::new();
    let kept = titles
        .iter()
        .filter(|t| keepable(t) && seen.insert((t.kind.as_str(), t.tmdb.as_str())))
        .take(LIST_KEPT_AT_MOST);
    for (position, title) in kept.enumerate() {
        let position = i64::try_from(position).unwrap_or(i64::MAX);
        sqlx::query!(
            "INSERT INTO tmdb_list_entries (list, position, kind, tmdb, date) VALUES (?1, ?2, ?3, ?4, ?5)",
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

/// Each list's titles in turn, the first of each, then the second, …,
/// each title once.
fn in_turn(lists: Vec<Vec<Key>>) -> Vec<Key> {
    let mut lists: Vec<std::vec::IntoIter<Key>> = lists.into_iter().map(Vec::into_iter).collect();
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    loop {
        let mut any = false;
        for list in &mut lists {
            if let Some(key) = list.next() {
                any = true;
                if seen.insert(key.clone()) {
                    all.push(key);
                }
            }
        }
        if !any {
            return all;
        }
    }
}

impl Catalog {
    /// Whether TMDB's lists are due to be fetched: a day after they last
    /// were, or an hour after they last couldn't be. A few minutes early,
    /// as the hourly job looks.
    pub async fn tmdb_lists_due(&self) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let state =
            sqlx::query!("SELECT fetched, asked FROM tmdb_lists WHERE id = 0").fetch_optional(self.db.read()).await?;
        let (fetched, asked) = state.map(|s| (s.fetched, s.asked)).unwrap_or_default();
        let after = |at: Option<i64>, every: i64| at.is_none_or(|at| at > now || at <= now - (every - SLACK_MS));
        Ok(after(fetched, TMDB_LISTS_EVERY_MS) && after(asked, AN_HOUR_MS))
    }

    /// Keeps TMDB's lists for the day as `fetched` says, their titles kept
    /// as references, in the server's language.
    pub async fn keep_tmdb_lists(&self, fetched: &Fetched) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        match fetched {
            Fetched::Lists(lists) => {
                for (list, titles) in
                    [("trending", &lists.trending), ("popular", &lists.popular), ("upcoming", &lists.upcoming)]
                {
                    crate::not_here::keep(&mut tx, titles, now, Kept::Replaced).await?;
                    write_list(&mut tx, list, titles).await?;
                }
                sqlx::query!("UPDATE tmdb_lists SET fetched = ?1, asked = ?1 WHERE id = 0", now)
                    .execute(&mut *tx)
                    .await?;
            }
            Fetched::Failed => {
                sqlx::query!("UPDATE tmdb_lists SET asked = ?1 WHERE id = 0", now).execute(&mut *tx).await?;
            }
            Fetched::NoTmdb => {
                // Without TMDB there are no lists, rather than old ones.
                sqlx::query!("DELETE FROM tmdb_list_entries").execute(&mut *tx).await?;
                sqlx::query!("UPDATE tmdb_lists SET asked = ?1 WHERE id = 0", now).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Requests' rows for `profile`, of the `kinds` (`movie`, `show`) a
    /// library it sees takes requests for, in order: Trending this week,
    /// Popular, Coming to cinemas and More like what you requested, of
    /// titles that aren't here only. Who may see them is the API's to
    /// decide.
    pub async fn requests_rows(&self, profile: Uuid, kinds: &[&str]) -> Result<Vec<RequestsRow>, CatalogError> {
        let listed = self.listed(profile, kinds, None).await?;
        let not_here = self.not_here_of(&listed.lists).await?;
        // A title in the first line of a row shown above moves to the end
        // of this one, so rows lead with titles of their own where they
        // have them; every row keeps its titles, so no row goes for it.
        // Coming to cinemas keeps its order, soonest first: its 20 most
        // popular still to come, by date.
        let mut led: HashSet<Key> = HashSet::new();
        let mut shown = Vec::new();
        for (kind, keys) in listed.lists {
            // One past the row's 20: whether its list holds more.
            let mut kept = kept(keys, &not_here, REQUESTS_ROW_AT_MOST + 1);
            let more = kept.len() > REQUESTS_ROW_AT_MOST;
            kept.truncate(REQUESTS_ROW_AT_MOST);
            if kept.len() < REQUESTS_ROW_AT_LEAST {
                continue;
            }
            if kind == RequestsRowKind::Cinemas {
                soonest_first(&mut kept, &listed.out);
            } else {
                // Stable: those not led with above first, each in the row's order.
                kept.sort_by_key(|(key, _)| led.contains(key));
            }
            led.extend(kept.iter().take(REQUESTS_ROW_AT_LEAST).map(|(key, _)| key.clone()));
            shown.push(RequestsRow { kind, titles: row_titles(kind, kept, &listed.out), more });
        }
        Ok(shown)
    }

    /// A row's whole list, for its See all: as [`Self::requests_rows`]
    /// gives the row, at most [`REQUESTS_LIST_AT_MOST`] titles
    /// ([`LIKE_REQUESTED_AT_MOST`] of More like what you requested), in
    /// the list's own order (a title led with by a row above isn't moved
    /// back: that's only across rows), and however few there are.
    pub async fn requests_list(
        &self,
        profile: Uuid,
        kinds: &[&str],
        kind: RequestsRowKind,
    ) -> Result<Vec<RequestsRowTitle>, CatalogError> {
        let listed = self.listed(profile, kinds, Some(kind)).await?;
        let not_here = self.not_here_of(&listed.lists).await?;
        let at_most =
            if kind == RequestsRowKind::LikeRequested { LIKE_REQUESTED_AT_MOST } else { REQUESTS_LIST_AT_MOST };
        let keys = listed.lists.into_iter().flat_map(|(_, keys)| keys).collect();
        let mut kept = kept(keys, &not_here, at_most);
        if kind == RequestsRowKind::Cinemas {
            soonest_first(&mut kept, &listed.out);
        }
        Ok(row_titles(kind, kept, &listed.out))
    }

    /// The lists Requests' rows are made of, in order (or only `only`'s),
    /// each title of the `kinds` only, here or not, and when Coming to
    /// cinemas' are out.
    async fn listed(
        &self,
        profile: Uuid,
        kinds: &[&str],
        only: Option<RequestsRowKind>,
    ) -> Result<Listed, CatalogError> {
        let wanted = |kind| only.is_none_or(|only| only == kind);
        // Only the list asked for, where one is.
        let only_list = only.map(|only| match only {
            RequestsRowKind::Trending => "trending",
            RequestsRowKind::Popular => "popular",
            RequestsRowKind::Cinemas => "upcoming",
            RequestsRowKind::LikeRequested => "",
        });
        let entries = sqlx::query!(
            r#"SELECT list AS "list!: String", kind AS "kind!: String", tmdb AS "tmdb!: String", date
               FROM tmdb_list_entries WHERE ?1 IS NULL OR list = ?1 ORDER BY list, position"#,
            only_list
        )
        .fetch_all(self.db.read())
        .await?;
        let mut lists: HashMap<String, Vec<(Key, Option<String>)>> = HashMap::new();
        for entry in entries {
            lists.entry(entry.list).or_default().push(((entry.kind, entry.tmdb), entry.date));
        }
        let mut list = |name: &str| lists.remove(name).unwrap_or_default();
        let keys = |list: Vec<(Key, Option<String>)>| list.into_iter().map(|(key, _)| key).collect::<Vec<_>>();
        let (trending, popular) = (keys(list("trending")), keys(list("popular")));
        // Only what's still to come, in TMDB's order (the most popular
        // first): each row or list is put soonest first once it's chosen
        // (`soonest_first`).
        let today = context::time::date(self.context.zone().day_at(self.context.now_ms()));
        let cinemas: Vec<(Key, String)> = list("upcoming")
            .into_iter()
            .filter_map(|(key, date)| date.filter(|d| d.as_str() >= today.as_str()).map(|d| (key, d)))
            .collect();
        let out: HashMap<Key, String> = cinemas.iter().cloned().collect();
        let cinemas: Vec<Key> = cinemas.into_iter().map(|(key, _)| key).collect();
        let like =
            if wanted(RequestsRowKind::LikeRequested) { self.like_requested(profile).await? } else { Vec::new() };
        let lists = [
            (RequestsRowKind::Trending, trending),
            (RequestsRowKind::Popular, popular),
            (RequestsRowKind::Cinemas, cinemas),
            (RequestsRowKind::LikeRequested, like),
        ]
        .into_iter()
        .filter(|(kind, _)| wanted(*kind))
        .map(|(kind, keys)| (kind, keys.into_iter().filter(|(k, _)| kinds.contains(&k.as_str())).collect()))
        .collect();
        Ok(Listed { lists, out })
    }

    /// Everything `lists` name that's kept and isn't here, read at once.
    async fn not_here_of(
        &self,
        lists: &[(RequestsRowKind, Vec<Key>)],
    ) -> Result<HashMap<Key, TitleNotHere>, CatalogError> {
        let asked: Vec<(&str, &str)> =
            lists.iter().flat_map(|(_, keys)| keys).map(|(kind, tmdb)| (kind.as_str(), tmdb.as_str())).collect();
        Ok(self
            .titles_not_here(&asked)
            .await?
            .into_iter()
            .map(|title| ((title.kind.clone(), title.tmdb.clone()), title))
            .collect())
    }

    /// More like what you requested: TMDB's recommendations for the works
    /// of `profile`'s latest requests (a season's being its show's, as
    /// it's kept), from each in turn, each title once, as its refresh kept
    /// them.
    async fn like_requested(&self, profile: Uuid) -> Result<Vec<Key>, CatalogError> {
        let rows = sqlx::query!(
            r#"WITH latest AS (
                 SELECT work_id, max(made) AS made FROM requests WHERE profile_id = ?1
                 GROUP BY work_id ORDER BY max(made) DESC, work_id LIMIT ?2
               )
               SELECT l.work_id AS "work!: Uuid", w.kind AS "kind!: String", r.value AS "tmdb!: String"
               FROM latest l JOIN works w ON w.id = l.work_id AND w.kind IN ('movie', 'show')
                 JOIN work_related r ON r.work_id = l.work_id AND r.list = 'recommended' AND r.provider = 'tmdb'
               ORDER BY l.made DESC, l.work_id, r.position"#,
            profile,
            LIKE_REQUESTED_FROM
        )
        .fetch_all(self.db.read())
        .await?;
        let mut lists: Vec<(Uuid, Vec<Key>)> = Vec::new();
        for row in rows {
            match lists.last_mut() {
                Some((work, keys)) if *work == row.work => keys.push((row.kind, row.tmdb)),
                _ => lists.push((row.work, vec![(row.kind, row.tmdb)])),
            }
        }
        Ok(in_turn(lists.into_iter().map(|(_, keys)| keys).collect()))
    }
}

/// Requests' lists, as [`Catalog::listed`] reads them.
struct Listed {
    lists: Vec<(RequestsRowKind, Vec<Key>)>,
    /// When each of Coming to cinemas' is out: `YYYY-MM-DD`.
    out: HashMap<Key, String>,
}

/// The first `at_most` of `keys` that are kept and not here. Each list
/// holds a title once (`write_list`, `in_turn`).
fn kept(keys: Vec<Key>, not_here: &HashMap<Key, TitleNotHere>, at_most: usize) -> Vec<(Key, TitleNotHere)> {
    keys.into_iter().filter_map(|key| not_here.get(&key).cloned().map(|title| (key, title))).take(at_most).collect()
}

/// Coming to cinemas' titles, once chosen in TMDB's order, the soonest
/// first; on one day, as TMDB has them.
fn soonest_first(kept: &mut [(Key, TitleNotHere)], out: &HashMap<Key, String>) {
    kept.sort_by(|(a, _), (b, _)| out.get(a).cmp(&out.get(b)));
}

/// A row's titles, Coming to cinemas' with when each is out.
fn row_titles(
    kind: RequestsRowKind,
    kept: Vec<(Key, TitleNotHere)>,
    out: &HashMap<Key, String>,
) -> Vec<RequestsRowTitle> {
    kept.into_iter()
        .map(|(key, title)| RequestsRowTitle {
            out: (kind == RequestsRowKind::Cinemas).then(|| out.get(&key).cloned()).flatten(),
            title,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: &str) -> Key {
        ("movie".into(), n.into())
    }

    #[test]
    fn lists_give_their_titles_in_turn_each_once() {
        let lists = vec![vec![key("1"), key("2"), key("3")], vec![key("9")], vec![key("2"), key("8")]];
        let ids: Vec<String> = in_turn(lists).into_iter().map(|(_, tmdb)| tmdb).collect();
        assert_eq!(ids, ["1", "9", "2", "8", "3"]);
    }
}
