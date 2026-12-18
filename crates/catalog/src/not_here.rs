//! Titles that aren't here (automation.md#titles-that-arent-here): movies
//! and shows the server has no copy of, kept as TMDB references, not works
//! (catalog.md#availability-and-wants), from what TMDB's lists already
//! gave (a search, a work's recommendations, a person's credits) or their
//! own details. Each is matched to works by its TMDB id as it's read: one
//! the server has, whether or not a profile sees it, is never given as one
//! that isn't here.
//!
//! A reference is kept a week from when it was fetched, then fetched again
//! only when it's shown ([`TITLES_KEPT_MS`]); one in someone's My List is
//! kept until it's taken out, and becomes the work in My List as soon as
//! a work gains its TMDB id, by a request ([`Catalog::work_for_title`]) or
//! otherwise (the database's `my_list_titles_arrived`). Who may be shown
//! them is the API's to decide: the catalog only keeps them.

use std::collections::HashSet;

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::scanned::{Guess, Library};
use crate::watched::{DataField, PeopleChange};
use crate::{Catalog, CatalogError, ListChanged};

type Tx = Transaction<'static, Sqlite>;

/// How long a reference is kept from when it was fetched: a week. After
/// it, it's fetched again when shown, and goes unless My List holds it.
pub const TITLES_KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// How long a work's recommendations wait before they're asked for again
/// for references they're missing (one TMDB listed without a title): a
/// day, so a page shown often doesn't ask each time.
const MISSING_ASKED_AGAIN_MS: i64 = 24 * 60 * 60 * 1000;

/// The most titles one profile's My List holds that aren't here.
pub const LISTED_TITLES_AT_MOST: i64 = 500;

/// A title that isn't here, as a provider's list or its own details give
/// it, to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTitle {
    /// `movie` or `show`.
    pub kind: String,
    /// TMDB's id for it.
    pub tmdb: String,
    pub title: String,
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    /// Where TMDB keeps its poster.
    pub poster_url: Option<String>,
    /// A show's season numbers, from its own details.
    pub seasons: Option<Vec<u32>>,
}

/// A title that isn't here, as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleNotHere {
    /// `movie` or `show`.
    pub kind: String,
    pub tmdb: String,
    pub title: String,
    pub date: Option<String>,
    pub year: Option<i64>,
    pub overview: Option<String>,
    /// TMDB has a poster for it.
    pub has_poster: bool,
    /// Its poster's hash in the blob store, once fetched.
    pub poster: Option<String>,
    /// A show's season numbers, once its own details were fetched.
    pub seasons: Option<Vec<u32>>,
    /// When it was fetched, ms since 1970.
    pub fetched: i64,
}

/// A title that isn't here a person is credited in, with their parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonTitleNotHere {
    pub title: TitleNotHere,
    /// (role, character), cast first, in TMDB's order.
    pub roles: Vec<(String, String)>,
}

/// A work's recommendations that aren't here ([`Catalog::recommended_not_here`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecommendedNotHere {
    /// Those kept, in TMDB's order.
    pub titles: Vec<TitleNotHere>,
    /// Their references are out of date, or some are missing: the work's
    /// lists are due to be asked for again, by its kind (`movie`, `show`)
    /// and TMDB's id for it.
    pub due: Option<(String, String)>,
}

/// A person's credits to fetch ([`Catalog::person_titles_due`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonTitlesDue {
    /// TMDB's id for them.
    pub tmdb: String,
    /// The language their text is in.
    pub language: String,
}

/// A row of `titles_absent`, as read.
struct Row {
    kind: String,
    tmdb: String,
    title: String,
    date: Option<String>,
    year: Option<i64>,
    overview: Option<String>,
    poster_url: Option<String>,
    poster: Option<String>,
    seasons: Option<String>,
    fetched: i64,
}

impl From<Row> for TitleNotHere {
    fn from(r: Row) -> Self {
        Self {
            kind: r.kind,
            tmdb: r.tmdb,
            title: r.title,
            date: r.date,
            year: r.year,
            overview: r.overview,
            has_poster: r.poster_url.is_some(),
            poster: r.poster,
            seasons: r.seasons.and_then(|s| serde_json::from_str(&s).ok()),
            fetched: r.fetched,
        }
    }
}

/// Whether `title` is one of the kinds kept, with an id.
fn keepable(title: &NewTitle) -> bool {
    matches!(title.kind.as_str(), "movie" | "show") && !title.tmdb.is_empty()
}

/// How [`keep`] treats a reference already kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kept {
    /// Replaced: what's given is in the server's language (a search, a
    /// title's own details, More like this asked again).
    Replaced,
    /// Left as it is, filled in only where it has no overview or seasons,
    /// and not marked as fetched now: what's given came in another
    /// language (a library's, a person's), so a reference's text and
    /// poster don't change language with whichever list named it last,
    /// and one first kept so is fetched again in the server's when it's
    /// due.
    Known,
}

/// Keeps `titles`, as fetched `now`: new ones as given, and those kept as
/// `kept` says. An overview or seasons not given keep those known.
pub(crate) async fn keep(tx: &mut Tx, titles: &[NewTitle], now: i64, kept: Kept) -> Result<(), CatalogError> {
    for title in titles.iter().filter(|t| keepable(t)) {
        let seasons = title.seasons.as_ref().map(|s| serde_json::to_string(s).unwrap_or_else(|_| "[]".into()));
        let query = match kept {
            Kept::Replaced => sqlx::query!(
                "INSERT INTO titles_not_here (kind, tmdb, title, date, year, overview, poster_url, seasons, fetched)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (kind, tmdb) DO UPDATE SET title = excluded.title, date = excluded.date,
                     year = excluded.year, overview = coalesce(excluded.overview, overview),
                     poster_url = excluded.poster_url, seasons = coalesce(excluded.seasons, seasons),
                     fetched = excluded.fetched",
                title.kind,
                title.tmdb,
                title.title,
                title.date,
                title.year,
                title.overview,
                title.poster_url,
                seasons,
                now
            ),
            Kept::Known => sqlx::query!(
                "INSERT INTO titles_not_here (kind, tmdb, title, date, year, overview, poster_url, seasons, fetched)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (kind, tmdb) DO UPDATE SET overview = coalesce(overview, excluded.overview),
                     seasons = coalesce(seasons, excluded.seasons)",
                title.kind,
                title.tmdb,
                title.title,
                title.date,
                title.year,
                title.overview,
                title.poster_url,
                seasons,
                now
            ),
        };
        query.execute(&mut **tx).await?;
    }
    Ok(())
}

/// Forgets the references fetched before `before` that nothing could have
/// a picture of (no poster fetched) and no My List, person's credits,
/// Discover's lists or work's recommendations name: what keeping works' lists piles up where
/// no one is shown them.
pub(crate) async fn forget_unshown(tx: &mut Tx, before: i64) -> Result<(), CatalogError> {
    sqlx::query!(
        "DELETE FROM titles_not_here
         WHERE fetched < ?1 AND poster IS NULL
           AND NOT EXISTS (SELECT 1 FROM my_list_titles m WHERE m.kind = titles_not_here.kind
                           AND m.tmdb = titles_not_here.tmdb)
           AND NOT EXISTS (SELECT 1 FROM person_titles c WHERE c.kind = titles_not_here.kind
                           AND c.tmdb = titles_not_here.tmdb)
           AND NOT EXISTS (SELECT 1 FROM discover_entries d WHERE d.kind = titles_not_here.kind
                           AND d.tmdb = titles_not_here.tmdb)
           AND NOT EXISTS (SELECT 1 FROM work_related r JOIN works w ON w.id = r.work_id
                           WHERE r.provider = 'tmdb' AND r.list = 'recommended' AND r.value = titles_not_here.tmdb
                             AND w.kind = titles_not_here.kind)",
        before
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The work TMDB's id `tmdb` of `kind` is, whether or not a profile sees
/// it.
async fn work_by_tmdb(conn: &mut sqlx::SqliteConnection, kind: &str, tmdb: &str) -> Result<Option<Uuid>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT work_id AS "work!: Uuid" FROM work_ids WHERE provider = 'tmdb' AND kind = ?1 AND value = ?2"#,
        kind,
        tmdb
    )
    .fetch_optional(conn)
    .await?)
}

/// The keys as JSON, `[["movie", "949"], …]`, for `json_each`.
fn keys_json<'a>(keys: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let keys: Vec<[&str; 2]> = keys.into_iter().map(|(kind, tmdb)| [kind, tmdb]).collect();
    serde_json::to_string(&keys).unwrap_or_else(|_| "[]".into())
}

impl Catalog {
    /// Keeps `titles` that aren't here, in the server's language, as
    /// fetched now ([`keep`]).
    pub async fn keep_titles(&self, titles: &[NewTitle]) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        keep(&mut tx, titles, now, Kept::Replaced).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The work here that TMDB's id `tmdb` of `kind` (`movie`, `show`) is:
    /// any work, whether or not a profile sees it.
    pub async fn work_by_tmdb(&self, kind: &str, tmdb: &str) -> Result<Option<Uuid>, CatalogError> {
        let mut conn = self.db.read().acquire().await?;
        work_by_tmdb(&mut conn, kind, tmdb).await
    }

    /// The titles `keys` (kind and TMDB id) name that are kept and aren't
    /// here, in the order asked, each once.
    pub async fn titles_not_here(&self, keys: &[(&str, &str)]) -> Result<Vec<TitleNotHere>, CatalogError> {
        let wanted = keys_json(keys.iter().copied());
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT t.kind AS "kind!: String", t.tmdb AS "tmdb!: String", t.title AS "title!: String",
                      t.date AS "date?: String", t.year AS "year?: i64", t.overview AS "overview?: String",
                      t.poster_url AS "poster_url?: String", t.poster AS "poster?: String",
                      t.seasons AS "seasons?: String", t.fetched AS "fetched!: i64"
               FROM json_each(?1) k
               JOIN titles_absent t ON t.kind = json_extract(k.value, '$[0]') AND t.tmdb = json_extract(k.value, '$[1]')
               ORDER BY k.key"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        let mut seen = HashSet::new();
        Ok(rows.into_iter().filter(|r| seen.insert((r.kind.clone(), r.tmdb.clone()))).map(Into::into).collect())
    }

    /// The title of `kind` with TMDB's id `tmdb`, if it's kept and isn't
    /// here.
    pub async fn title_not_here(&self, kind: &str, tmdb: &str) -> Result<Option<TitleNotHere>, CatalogError> {
        Ok(self.titles_not_here(&[(kind, tmdb)]).await?.pop())
    }

    /// Whether `title` is due to be fetched again for its page: it was
    /// fetched over a week ago, or is a show whose seasons aren't known.
    pub fn title_due(&self, title: &TitleNotHere) -> bool {
        title.fetched < self.context.now_ms() - TITLES_KEPT_MS || (title.kind == "show" && title.seasons.is_none())
    }

    /// `work`'s recommendations that aren't here, as kept, in TMDB's
    /// order, and whether its lists are due to be asked for again: they
    /// were asked for over a week ago, or a day ago with a reference
    /// missing or out of date.
    pub async fn recommended_not_here(&self, work: Uuid) -> Result<RecommendedNotHere, CatalogError> {
        let now = self.context.now_ms();
        let Some(asked) = sqlx::query!(
            r#"SELECT w.related_fetched, w.kind AS "kind!: String", i.value AS "value?: String",
                      (SELECT json_group_array(r.value) FROM (
                           SELECT r.value FROM work_related r
                           WHERE r.work_id = w.id AND r.list = 'recommended' AND r.provider = 'tmdb'
                             AND NOT EXISTS (SELECT 1 FROM work_ids o WHERE o.provider = 'tmdb' AND o.kind = w.kind
                                             AND o.value = r.value)
                           ORDER BY r.position) r) AS "absent!: String"
               FROM works w
               LEFT JOIN work_ids i ON i.work_id = w.id AND i.provider = 'tmdb' AND i.kind = w.kind
               WHERE w.id = ?1 AND w.kind IN ('movie', 'show') LIMIT 1"#,
            work
        )
        .fetch_optional(self.db.read())
        .await?
        else {
            return Ok(RecommendedNotHere::default());
        };
        let absent: Vec<String> = serde_json::from_str(&asked.absent).unwrap_or_default();
        let keys: Vec<(&str, &str)> = absent.iter().map(|value| (asked.kind.as_str(), value.as_str())).collect();
        let titles = self.titles_not_here(&keys).await?;
        let wanting = titles.len() < keys.len() || titles.iter().any(|t| t.fetched < now - TITLES_KEPT_MS);
        let fetched = asked.related_fetched.unwrap_or(0);
        let due = fetched < now - TITLES_KEPT_MS || (wanting && fetched < now - MISSING_ASKED_AGAIN_MS);
        let due = asked.value.filter(|_| due).map(|value| (asked.kind.clone(), value));
        Ok(RecommendedNotHere { titles, due })
    }

    /// Writes `work`'s related lists, and the references of its
    /// recommendations, as asked for again when shown, in place of those
    /// it had: only while it still has TMDB's id `value` of its kind, so a
    /// match meanwhile keeps what it wrote. Whether they were written.
    pub async fn write_related_again(
        &self,
        work: Uuid,
        value: &str,
        related: &crate::Related,
    ) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        if !crate::related::still_asked(&mut tx, work, "tmdb", value, false).await? {
            return Ok(false);
        }
        crate::related::write(&mut tx, work, "tmdb", related, now, Kept::Replaced).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Marks `work`'s lists as asked for now, keeping them: for an answer
    /// that couldn't be read, asked again in a week, not at each showing.
    /// Only while it still has TMDB's id `value` and its lists (a match
    /// meanwhile asks for its own).
    pub async fn related_tried(&self, work: Uuid, value: &str) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        if crate::related::still_asked(&mut tx, work, "tmdb", value, false).await? {
            sqlx::query!(
                "UPDATE works SET related_fetched = ?2 WHERE id = ?1 AND related_fetched IS NOT NULL",
                work,
                now
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        Ok(())
    }

    /// TMDB's id for `person`, and the language of their text, when their
    /// credits are due to be fetched: never yet, or over a week ago.
    pub async fn person_titles_due(&self, person: Uuid) -> Result<Option<PersonTitlesDue>, CatalogError> {
        let before = self.context.now_ms() - TITLES_KEPT_MS;
        let row = sqlx::query!(
            r#"SELECT i.value, p.language FROM people p JOIN person_ids i ON i.person_id = p.id
               WHERE p.id = ?1 AND i.provider = 'tmdb' AND (p.titles_fetched IS NULL OR p.titles_fetched < ?2)
               LIMIT 1"#,
            person,
            before
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| PersonTitlesDue { tmdb: r.value, language: r.language }))
    }

    /// Writes `person`'s credits in titles (each with its role and
    /// character, in TMDB's order) in place of those kept, and keeps the
    /// titles, in the person's language ([`Kept::Known`]: new ones as
    /// fetched now, those kept left as they are); the credits as fetched
    /// now.
    pub async fn write_person_titles(
        &self,
        person: Uuid,
        credits: &[(NewTitle, String, String)],
    ) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let credits: Vec<&(NewTitle, String, String)> = credits.iter().filter(|(t, ..)| keepable(t)).collect();
        let titles: Vec<NewTitle> = {
            let mut seen = HashSet::new();
            credits.iter().filter(|(t, ..)| seen.insert((&t.kind, &t.tmdb))).map(|(t, ..)| t.clone()).collect()
        };
        let mut tx = self.db.write().await?;
        keep(&mut tx, &titles, now, Kept::Known).await?;
        sqlx::query!("DELETE FROM person_titles WHERE person_id = ?1", person).execute(&mut *tx).await?;
        for (position, (title, role, character)) in credits.into_iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            sqlx::query!(
                "INSERT INTO person_titles (person_id, kind, tmdb, role, character, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT DO NOTHING",
                person,
                title.kind,
                title.tmdb,
                role,
                character,
                position
            )
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query!("UPDATE people SET titles_fetched = ?2 WHERE id = ?1", person, now).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The titles that aren't here `person` is credited in, newest first,
    /// each with their parts in it, cast first.
    pub async fn person_titles(&self, person: Uuid) -> Result<Vec<PersonTitleNotHere>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT t.kind AS "kind!: String", t.tmdb AS "tmdb!: String", t.title AS "title!: String",
                      t.date AS "date?: String", t.year AS "year?: i64", t.overview AS "overview?: String",
                      t.poster_url AS "poster_url?: String", t.poster AS "poster?: String",
                      t.seasons AS "seasons?: String", t.fetched AS "fetched!: i64", c.role, c.character
               FROM person_titles c JOIN titles_absent t ON t.kind = c.kind AND t.tmdb = c.tmdb
               WHERE c.person_id = ?1
               ORDER BY COALESCE(t.date, CAST(t.year AS TEXT)) IS NULL, COALESCE(t.date, CAST(t.year AS TEXT)) DESC,
                        t.kind, t.tmdb, c.role != 'cast', c.position"#,
            person
        )
        .fetch_all(self.db.read())
        .await?;
        let mut titles: Vec<PersonTitleNotHere> = Vec::new();
        for r in rows {
            let part = (r.role, r.character);
            match titles.last_mut() {
                Some(last) if last.title.kind == r.kind && last.title.tmdb == r.tmdb => last.roles.push(part),
                _ => titles.push(PersonTitleNotHere {
                    title: TitleNotHere::from(Row {
                        kind: r.kind,
                        tmdb: r.tmdb,
                        title: r.title,
                        date: r.date,
                        year: r.year,
                        overview: r.overview,
                        poster_url: r.poster_url,
                        poster: r.poster,
                        seasons: r.seasons,
                        fetched: r.fetched,
                    }),
                    roles: vec![part],
                }),
            }
        }
        Ok(titles)
    }

    /// Where TMDB keeps the poster of the title of `kind` with TMDB's id
    /// `tmdb`, and its hash once fetched: `None` when it isn't kept, it's
    /// here, or TMDB has no poster of it.
    pub async fn title_poster(&self, kind: &str, tmdb: &str) -> Result<Option<(String, Option<String>)>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT poster_url AS "poster_url!: String", poster AS "poster?: String" FROM titles_absent
               WHERE kind = ?1 AND tmdb = ?2 AND poster_url IS NOT NULL"#,
            kind,
            tmdb
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| (r.poster_url, r.poster)))
    }

    /// Keeps `hash` as the poster of the title of `kind` and `tmdb`, as
    /// fetched from `url`: only while that's still its poster's address.
    /// Whether it was kept, and the pictures for the blob store to drop
    /// that nothing keeps now: the poster it had, or this one, not kept.
    pub async fn keep_title_poster(
        &self,
        kind: &str,
        tmdb: &str,
        url: &str,
        hash: &str,
    ) -> Result<(bool, Vec<String>), CatalogError> {
        let mut tx = self.db.write().await?;
        let old = sqlx::query_scalar!(
            r#"SELECT poster AS "poster?: String" FROM titles_not_here WHERE kind = ?1 AND tmdb = ?2 AND poster_url = ?3"#,
            kind,
            tmdb,
            url
        )
        .fetch_optional(&mut *tx)
        .await?;
        let (kept, unkept) = match old {
            Some(old) => {
                sqlx::query!(
                    "UPDATE titles_not_here SET poster = ?4, poster_from = ?3 WHERE kind = ?1 AND tmdb = ?2",
                    kind,
                    tmdb,
                    url,
                    hash
                )
                .execute(&mut *tx)
                .await?;
                (true, old.filter(|old| old != hash))
            }
            None => (false, Some(hash.to_owned())),
        };
        let mut gone = Vec::new();
        if let Some(unkept) = unkept
            && !crate::covers::blob_kept(&mut tx, &unkept).await?
        {
            gone.push(unkept);
        }
        tx.commit().await?;
        Ok((kept, gone))
    }

    /// Forgets the references fetched over a week ago that no My List,
    /// person's credits (fetched within the week) or Discover's lists hold, and people's
    /// credits fetched as long ago (fetched again when
    /// their page is next opened): the hashes of the posters gone, for the
    /// blob store to drop, those nothing else keeps. Not the title of
    /// `kind` and `tmdb`, being shown. Only a read when nothing is that
    /// old.
    pub async fn forget_stale_titles(&self, kind: &str, tmdb: &str) -> Result<Vec<String>, CatalogError> {
        let before = self.context.now_ms() - TITLES_KEPT_MS;
        let stale = sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64"
               WHERE EXISTS (SELECT 1 FROM titles_not_here t WHERE t.fetched < ?1 AND NOT (t.kind = ?2 AND t.tmdb = ?3)
                             AND NOT EXISTS (SELECT 1 FROM my_list_titles m WHERE m.kind = t.kind AND m.tmdb = t.tmdb)
                             AND NOT EXISTS (SELECT 1 FROM person_titles c WHERE c.kind = t.kind AND c.tmdb = t.tmdb)
                             AND NOT EXISTS (SELECT 1 FROM discover_entries d WHERE d.kind = t.kind AND d.tmdb = t.tmdb))
                  OR EXISTS (SELECT 1 FROM people WHERE titles_fetched IS NOT NULL AND titles_fetched < ?1)"#,
            before,
            kind,
            tmdb
        )
        .fetch_optional(self.db.read())
        .await?;
        if stale.is_none() {
            return Ok(Vec::new());
        }
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "DELETE FROM person_titles WHERE person_id IN
                 (SELECT id FROM people WHERE titles_fetched IS NOT NULL AND titles_fetched < ?1)",
            before
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "UPDATE people SET titles_fetched = NULL WHERE titles_fetched IS NOT NULL AND titles_fetched < ?1",
            before
        )
        .execute(&mut *tx)
        .await?;
        let posters = sqlx::query_scalar!(
            r#"DELETE FROM titles_not_here
               WHERE fetched < ?1 AND NOT (kind = ?2 AND tmdb = ?3)
                 AND NOT EXISTS (SELECT 1 FROM my_list_titles m WHERE m.kind = titles_not_here.kind
                                 AND m.tmdb = titles_not_here.tmdb)
                 AND NOT EXISTS (SELECT 1 FROM person_titles c WHERE c.kind = titles_not_here.kind
                                 AND c.tmdb = titles_not_here.tmdb)
                 AND NOT EXISTS (SELECT 1 FROM discover_entries d WHERE d.kind = titles_not_here.kind
                                 AND d.tmdb = titles_not_here.tmdb)
               RETURNING poster AS "poster?: String""#,
            before,
            kind,
            tmdb
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut gone = Vec::new();
        for hash in posters.into_iter().flatten() {
            if !gone.contains(&hash) && !crate::covers::blob_kept(&mut tx, &hash).await? {
                gone.push(hash);
            }
        }
        tx.commit().await?;
        Ok(gone)
    }

    /// Puts the title of `kind` with TMDB's id `tmdb` in `profile`'s My
    /// List, or takes it out: what it did, `None` when it isn't kept, or
    /// it's here (the work goes in My List instead). One already so is
    /// left as it is, keeping when it was added. Refused past
    /// [`LISTED_TITLES_AT_MOST`].
    pub async fn set_title_listed(
        &self,
        profile: Uuid,
        kind: &str,
        tmdb: &str,
        listed: bool,
    ) -> Result<Option<ListChanged>, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let found = sqlx::query!(
            r#"SELECT EXISTS (SELECT 1 FROM my_list_titles m WHERE m.profile_id = ?3 AND m.kind = t.kind
                              AND m.tmdb = t.tmdb) AS "was!: bool"
               FROM titles_absent t WHERE t.kind = ?1 AND t.tmdb = ?2"#,
            kind,
            tmdb,
            profile
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(found) = found else { return Ok(None) };
        if found.was == listed {
            return Ok(Some(ListChanged { was: found.was, now: listed }));
        }
        if listed {
            let held = sqlx::query_scalar!(
                r#"SELECT COUNT(*) AS "n!: i64" FROM my_list_titles WHERE profile_id = ?1"#,
                profile
            )
            .fetch_one(&mut *tx)
            .await?;
            if held >= LISTED_TITLES_AT_MOST {
                return Err(crate::invalid("tmdb", "catalog.invalid.myListFull"));
            }
            sqlx::query!(
                "INSERT INTO my_list_titles (profile_id, kind, tmdb, added) VALUES (?1, ?2, ?3, ?4)",
                profile,
                kind,
                tmdb,
                now
            )
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query!(
                "DELETE FROM my_list_titles WHERE profile_id = ?1 AND kind = ?2 AND tmdb = ?3",
                profile,
                kind,
                tmdb
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(Some(ListChanged { was: found.was, now: listed }))
    }

    /// Whether `profile`'s My List holds the title of `kind` and `tmdb`.
    pub async fn title_listed(&self, profile: Uuid, kind: &str, tmdb: &str) -> Result<bool, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64" FROM my_list_titles WHERE profile_id = ?1 AND kind = ?2 AND tmdb = ?3"#,
            profile,
            kind,
            tmdb
        )
        .fetch_optional(self.db.read())
        .await?
        .is_some())
    }

    /// The titles that aren't here in `profile`'s My List, the latest
    /// added first.
    pub async fn listed_titles(&self, profile: Uuid) -> Result<Vec<TitleNotHere>, CatalogError> {
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT t.kind AS "kind!: String", t.tmdb AS "tmdb!: String", t.title AS "title!: String",
                      t.date AS "date?: String", t.year AS "year?: i64", t.overview AS "overview?: String",
                      t.poster_url AS "poster_url?: String", t.poster AS "poster?: String",
                      t.seasons AS "seasons?: String", t.fetched AS "fetched!: i64"
               FROM my_list_titles m JOIN titles_absent t ON t.kind = m.kind AND t.tmdb = m.tmdb
               WHERE m.profile_id = ?1
               ORDER BY m.added DESC, t.kind, t.tmdb"#,
            profile
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// The work the title of `kind` with TMDB's id `tmdb` is, made from
    /// its reference when the server has none, in `library`'s language,
    /// for a request (automation.md#titles-that-arent-here): matching
    /// fills in what TMDB says of it. Every My List holding the title
    /// holds the work from then on. With whether it was made here, for a
    /// request that then fails to take away
    /// ([`Self::undo_work_for_title`]). `None` when there's no such
    /// work and the title isn't kept, or there's no such library.
    pub async fn work_for_title(
        &self,
        kind: &str,
        tmdb: &str,
        library: Uuid,
    ) -> Result<Option<(Uuid, bool)>, CatalogError> {
        let kind: &'static str = match kind {
            "movie" => "movie",
            "show" => "show",
            _ => return Ok(None),
        };
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(language) = sqlx::query_scalar!("SELECT language FROM libraries WHERE id = ?1", library)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(None);
        };
        if let Some(work) = work_by_tmdb(&mut tx, kind, tmdb).await? {
            return Ok(Some((work, false)));
        }
        let Some(title) =
            sqlx::query!("SELECT title, year FROM titles_not_here WHERE kind = ?1 AND tmdb = ?2", kind, tmdb)
                .fetch_optional(&mut *tx)
                .await?
        else {
            return Ok(None);
        };
        let guess = Guess {
            kind,
            title: title.title,
            year: title.year.and_then(|y| i32::try_from(y).ok()),
            ids: vec![("tmdb", tmdb.to_owned())],
            edition: None,
            episode: None,
        };
        let seq = crate::next_seq(&mut tx).await?;
        // Not a location's: what's made isn't of a folder.
        let library = Library { id: library, language, location: Uuid::nil() };
        let work = self.work_for(&mut tx, &library, &guess, None, None, seq, now).await?;
        // In the library, for matching to ask in its language.
        crate::requested::place(&mut tx, work, library.id).await?;
        // Made with this change's number; one taken on (a work in the
        // library without an id, of its title and year) has its own.
        let made = sqlx::query_scalar!(r#"SELECT seq = ?2 AS "made!: bool" FROM works WHERE id = ?1"#, work, seq)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        self.told_my_list_moves().await;
        Ok(Some((work, made)))
    }

    /// Undoes the work [`Self::work_for_title`] made for a request that
    /// then failed: it goes, its seasons and episodes first, unless
    /// something else keeps it meanwhile (catalog.md#when-works-go): a
    /// copy, a want or request, anybody's data besides My List, a
    /// collection or playlist. Once it's gone, each My List that held it
    /// holds the title of `kind` and `tmdb` again, keeping when it was
    /// added (as far as [`LISTED_TITLES_AT_MOST`] allows), told; the
    /// reference is kept again from the work where it's gone meanwhile.
    /// A work kept stays as it is, in those lists. Whether it went.
    pub async fn undo_work_for_title(&self, work: Uuid, kind: &str, tmdb: &str) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO titles_not_here (kind, tmdb, title, year, fetched)
             SELECT ?2, ?3, w.title, w.year, ?4 FROM works w WHERE w.id = ?1
             ON CONFLICT DO NOTHING",
            work,
            kind,
            tmdb,
            now
        )
        .execute(&mut *tx)
        .await?;
        let listed = sqlx::query!(
            r#"SELECT profile_id AS "profile!: Uuid", listed AS "listed!: i64" FROM work_states
               WHERE work_id = ?1 AND listed IS NOT NULL"#,
            work
        )
        .fetch_all(&mut *tx)
        .await?;
        // An episode before its season, a season before its show.
        let mut tree = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM works WHERE root_id = ?1 AND id != ?1
               ORDER BY kind = 'episode' DESC"#,
            work
        )
        .fetch_all(&mut *tx)
        .await?;
        tree.push(work);
        for id in tree {
            // A profile's state that held only its My List entry goes with it.
            sqlx::query!(
                "DELETE FROM works WHERE id = ?1
                   AND NOT EXISTS (SELECT 1 FROM copies WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM wants WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM requests WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM works c WHERE (c.parent_id = ?1 OR c.root_id = ?1) AND c.id != ?1)
                   AND NOT EXISTS (SELECT 1 FROM work_states WHERE work_id = ?1
                                     AND (watched != 0 OR times_watched != 0 OR last_watched IS NOT NULL
                                          OR rating IS NOT NULL OR edition_key IS NOT NULL OR tracks IS NOT NULL
                                          OR hidden != 0 OR following IS NOT NULL OR mark_changes != 0))
                   AND NOT EXISTS (SELECT 1 FROM progress WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM history WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM collection_works WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM playlist_entries WHERE work_id = ?1)",
                id
            )
            .execute(&mut *tx)
            .await?;
        }
        let kept =
            sqlx::query_scalar!("SELECT 1 AS kept FROM works WHERE id = ?1", work).fetch_optional(&mut *tx).await?;
        if kept.is_some() {
            // Nothing of it undone: dropped, the transaction rolls back.
            return Ok(false);
        }
        let mut changes = Vec::with_capacity(listed.len());
        for row in listed {
            sqlx::query!(
                "INSERT INTO my_list_titles (profile_id, kind, tmdb, added)
                 SELECT ?1, ?2, ?3, ?4
                 WHERE (SELECT COUNT(*) FROM my_list_titles WHERE profile_id = ?1) < ?5
                 ON CONFLICT DO NOTHING",
                row.profile,
                kind,
                tmdb,
                row.listed,
                LISTED_TITLES_AT_MOST
            )
            .execute(&mut *tx)
            .await?;
            let seq = crate::watched::next_seq(&mut tx, row.profile).await?;
            changes.push(PeopleChange::one(row.profile, work, seq, vec![DataField::Listed]));
        }
        tx.commit().await?;
        for change in changes {
            self.changed(change);
        }
        Ok(true)
    }

    /// [`Self::tell_my_list_moves`] after a write that may have moved
    /// some: one it can't tell is logged, and told with the next.
    pub(crate) async fn told_my_list_moves(&self) {
        if let Err(err) = self.tell_my_list_moves().await {
            tracing::warn!("My List's titles that arrived can't be told: {err}");
        }
    }

    /// Tells those listening of the My List entries that became works as
    /// the works gained their TMDB ids (the database's
    /// `my_list_titles_arrived`): a scan, a match or a request tells them
    /// as it ends. Only a read when there are none.
    pub async fn tell_my_list_moves(&self) -> Result<(), CatalogError> {
        let any = sqlx::query_scalar!(r#"SELECT 1 AS "one!: i64" FROM my_list_moved LIMIT 1"#)
            .fetch_optional(self.db.read())
            .await?;
        if any.is_none() {
            return Ok(());
        }
        let mut tx = self.db.write().await?;
        let moved = sqlx::query!(
            r#"DELETE FROM my_list_moved
               RETURNING profile_id AS "profile!: Uuid", work_id AS "work!: Uuid", seq AS "seq!: i64""#
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        for m in moved {
            self.changed(PeopleChange::one(m.profile, m.work, m.seq, vec![DataField::Listed]));
        }
        Ok(())
    }
}
