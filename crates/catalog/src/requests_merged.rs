//! Requests as their works merge (automation.md#phase-7-requests-through-radarr-and-sonarr,
//! "A work merged"): each goes to the work its own became, placed in its
//! library there. One that meets its profile's own of that work becomes
//! one request with it, on whichever connection still takes it, and what
//! that connection wasn't asked for yet is kept to send
//! ([`crate::Catalog::requests_to_send`]).

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::requested::{Asked, place};
use crate::{Catalog, CatalogError};

/// A request as a merge reads it.
struct Merging {
    id: Uuid,
    profile: Uuid,
    library: Uuid,
    connection: Uuid,
    /// Its connection is still there.
    connected: bool,
    title: Option<i64>,
    asked: Asked,
    made: i64,
    coming_since: Option<i64>,
}

/// Moves the requests of `from` to `into`, a movie or show it merges into,
/// once its wants (its episodes', for a show) are there, before `from`
/// goes.
pub(crate) async fn merge_requests(
    tx: &mut Transaction<'static, Sqlite>,
    from: Uuid,
    into: Uuid,
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    let moving = requests_of(tx, from).await?;
    if moving.is_empty() {
        return Ok(());
    }
    let mut there = requests_of(tx, into).await?;
    for request in moving {
        match there.iter().position(|o| (o.profile, o.library) == (request.profile, request.library)) {
            Some(at) => {
                let own = there.swap_remove(at);
                // The one already there stays, unless only the other's
                // connection is left to get anything.
                let (kept, gone) = if request.connected && !own.connected { (request, own) } else { (own, request) };
                fold(tx, &kept, &gone, (from, into), seq, now).await?;
            }
            None => {
                sqlx::query!("UPDATE requests SET work_id = ?2, seq = ?3 WHERE id = ?1", request.id, into, seq)
                    .execute(&mut **tx)
                    .await?;
                place(tx, into, request.library).await?;
            }
        }
    }
    Ok(())
}

/// The requests of `work`, the first made first.
async fn requests_of(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<Vec<Merging>, CatalogError> {
    let rows = sqlx::query!(
        r#"SELECT r.id AS "id!: Uuid", r.profile_id AS "profile!: Uuid", r.library_id AS "library!: Uuid",
                  r.connection_id AS "connection!: Uuid", r.title_id, r.episodes, r.seasons, r.made,
                  r.coming_since,
                  EXISTS (SELECT 1 FROM connections c WHERE c.id = r.connection_id) AS "connected!: bool"
           FROM requests r WHERE r.work_id = ?1 ORDER BY r.made, r.id"#,
        work
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| Merging {
            id: r.id,
            profile: r.profile,
            library: r.library,
            connection: r.connection,
            connected: r.connected,
            title: r.title_id,
            asked: Asked::read(&r.episodes, r.seasons.as_deref()),
            made: r.made,
            coming_since: r.coming_since,
        })
        .collect())
}

/// Makes one request, of `into`, of a profile's two as `from` merges into
/// it: `kept` asks for what either did, with both's wants, and `gone` goes.
async fn fold(
    tx: &mut Transaction<'static, Sqlite>,
    kept: &Merging,
    gone: &Merging,
    (from, into): (Uuid, Uuid),
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    // Two titles of one service are as far apart as two services: what one
    // was asked for, the other wasn't.
    let elsewhere = kept.connection != gone.connection;
    let apart = elsewhere || kept.title.zip(gone.title).is_some_and(|(kept, gone)| kept != gone);
    if apart && gone.connected {
        // Of the same service, what's still asked of `into` there is asked
        // of the title kept.
        release(tx, gone, if elsewhere { into } else { from }, into).await?;
    }
    if !apart {
        sqlx::query!("UPDATE requests_to_send SET request_id = ?2 WHERE request_id = ?1", gone.id, kept.id)
            .execute(&mut **tx)
            .await?;
    }
    let joined = join_wants(tx, kept, gone).await?;
    if apart && !elsewhere {
        // How the other title was coming along says nothing of this one.
        let joined = crate::ids_json(&joined);
        sqlx::query!(
            "UPDATE wants SET state = 'wanted', note = NULL, progress = NULL, done_at = NULL, ended = NULL,
                              since = ?2, seq = ?3
             WHERE id IN (SELECT unhex(value) FROM json_each(?1))",
            joined,
            now,
            seq
        )
        .execute(&mut **tx)
        .await?;
    }
    let unsent = gone.asked.beyond(&kept.asked);
    if apart && !(unsent.is_empty() && joined.is_empty()) {
        let (episodes, seasons) = unsent.stored();
        let seasons = seasons.unwrap_or_else(|| "[]".to_owned());
        let wants = crate::ids_json(&joined);
        sqlx::query!(
            "INSERT INTO requests_to_send (request_id, episodes, seasons, wants) VALUES (?1, ?2, ?3, ?4)",
            kept.id,
            episodes,
            seasons,
            wants
        )
        .execute(&mut **tx)
        .await?;
    }
    // First, so the kept one can take its place (`requests_one`). Its wants
    // that the kept one didn't join go (`requests_wants_go`), and those no
    // one left on its connection asks for are the kept one's connection's
    // to get (`wants_follow_requests`).
    sqlx::query!("DELETE FROM requests WHERE id = ?1", gone.id).execute(&mut **tx).await?;
    let (episodes, seasons) = kept.asked.with(&gone.asked).stored();
    let made = kept.made.min(gone.made);
    let coming_since = kept.coming_since.into_iter().chain(gone.coming_since).min();
    let title = kept.title.or(gone.title.filter(|_| !elsewhere));
    sqlx::query!(
        "UPDATE requests SET work_id = ?2, episodes = ?3, seasons = ?4, made = ?5, coming_since = ?6, title_id = ?7,
                             seq = ?8
         WHERE id = ?1",
        kept.id,
        into,
        episodes,
        seasons,
        made,
        coming_since,
        title,
        seq
    )
    .execute(&mut **tx)
    .await?;
    place(tx, into, kept.library).await
}

/// Joins `kept` to the wants of `gone`, but the open ones of a work it has
/// its own open want of. A failed one gives way to one that hasn't. The
/// open ones joined.
async fn join_wants(
    tx: &mut Transaction<'static, Sqlite>,
    kept: &Merging,
    gone: &Merging,
) -> Result<Vec<Uuid>, CatalogError> {
    let failed = sqlx::query_scalar!(
        r#"DELETE FROM want_requests WHERE request_id = ?1 AND want_id IN (
               SELECT o.id FROM wants o JOIN want_requests k ON k.want_id = o.id AND k.request_id = ?1
               JOIN wants w ON w.work_id = o.work_id JOIN want_requests g ON g.want_id = w.id AND g.request_id = ?2
               WHERE o.state = 'failed' AND w.id != o.id AND w.state NOT IN ('met', 'missed', 'failed'))
           RETURNING want_id AS "id!: Uuid""#,
        kept.id,
        gone.id
    )
    .fetch_all(&mut **tx)
    .await?;
    drop_unasked(tx, &failed).await?;
    let joined = sqlx::query_scalar!(
        r#"INSERT OR IGNORE INTO want_requests (want_id, request_id)
           SELECT w.id, ?2 FROM want_requests v JOIN wants w ON w.id = v.want_id
           WHERE v.request_id = ?1
             AND (w.state IN ('met', 'missed') OR NOT EXISTS (
                  SELECT 1 FROM want_requests k JOIN wants o ON o.id = k.want_id
                  WHERE k.request_id = ?2 AND o.work_id = w.work_id AND o.state NOT IN ('met', 'missed')))
           RETURNING want_id AS "id!: Uuid""#,
        gone.id,
        kept.id
    )
    .fetch_all(&mut **tx)
    .await?;
    let joined = crate::ids_json(&joined);
    Ok(sqlx::query_scalar!(
        r#"SELECT id AS "id!: Uuid" FROM wants
           WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND state NOT IN ('met', 'missed')"#,
        joined
    )
    .fetch_all(&mut **tx)
    .await?)
}

impl Catalog {
    /// Leaves each request one want of each work, for those merged before
    /// [`count_work_once`] did.
    pub async fn count_requests_once(&self) -> Result<(), CatalogError> {
        let twice = sqlx::query_scalar!(
            r#"SELECT w.work_id AS "w!: Uuid" FROM want_requests v JOIN wants w ON w.id = v.want_id
               GROUP BY v.request_id, w.work_id HAVING count(*) > 1"#
        )
        .fetch_all(self.db.read())
        .await?;
        if twice.is_empty() {
            return Ok(());
        }
        let mut tx = self.db.write().await?;
        count_once(&mut tx, &twice).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// [`count_once`] for `work`, just merged into, and all that its own
/// requests want.
pub(crate) async fn count_work_once(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<(), CatalogError> {
    let twice = sqlx::query_scalar!(
        r#"SELECT w.work_id AS "w!: Uuid" FROM requests r JOIN want_requests v ON v.request_id = r.id
             JOIN wants w ON w.id = v.want_id
           WHERE r.work_id = ?1 GROUP BY r.id, w.work_id HAVING count(*) > 1
           UNION SELECT w.work_id FROM wants w JOIN want_requests v ON v.want_id = w.id
           WHERE w.work_id = ?1 GROUP BY v.request_id HAVING count(*) > 1"#,
        work
    )
    .fetch_all(&mut **tx)
    .await?;
    if twice.is_empty() { Ok(()) } else { count_once(tx, &twice).await }
}

/// Leaves each request one want of each of `works`, so it counts once. While
/// the work is in the library, that's the want met first, so it isn't new
/// again; else the open one, over one met whose copy has gone, and one on
/// its way over one that failed. An open want no request has left goes.
async fn count_once(tx: &mut Transaction<'static, Sqlite>, works: &[Uuid]) -> Result<(), CatalogError> {
    let works = crate::ids_json(works);
    let left = sqlx::query_scalar!(
        r#"DELETE FROM want_requests WHERE (want_id, request_id) IN (
               SELECT want_id, request_id FROM (
                   SELECT v.want_id, v.request_id, row_number() OVER (
                              PARTITION BY v.request_id, w.work_id
                              ORDER BY CASE WHEN w.state = 'met' AND EXISTS (
                                                    SELECT 1 FROM library_works l WHERE l.work_id = w.work_id
                                                      AND l.library_id = w.library_id AND l.copies > 0) THEN 0
                                            WHEN w.state NOT IN ('met', 'failed') THEN 1
                                            WHEN w.state = 'failed' THEN 2
                                            ELSE 3 END,
                                       w.ended, w.since, w.id) AS nth
                   FROM want_requests v JOIN wants w ON w.id = v.want_id
                   WHERE w.work_id IN (SELECT unhex(value) FROM json_each(?1)))
               WHERE nth > 1)
           RETURNING want_id AS "id!: Uuid""#,
        works
    )
    .fetch_all(&mut **tx)
    .await?;
    drop_unasked(tx, &left).await
}

/// Of `wants`, takes away the open ones no request is for.
async fn drop_unasked(tx: &mut Transaction<'static, Sqlite>, wants: &[Uuid]) -> Result<(), CatalogError> {
    let wants = crate::ids_json(wants);
    sqlx::query!(
        "DELETE FROM wants WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND state NOT IN ('met', 'missed')
           AND NOT EXISTS (SELECT 1 FROM want_requests WHERE want_id = wants.id)",
        wants
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Keeps `gone` to be taken back through its own connection, as a request
/// of `work`, by the ids of `into`, which has its work's now.
async fn release(
    tx: &mut Transaction<'static, Sqlite>,
    gone: &Merging,
    work: Uuid,
    into: Uuid,
) -> Result<(), CatalogError> {
    let (episodes, seasons) = gone.asked.stored();
    sqlx::query!(
        "INSERT INTO requests_released (connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb)
         SELECT ?1, ?2, ?3, ?4, ?5, max(CASE provider WHEN 'tmdb' THEN value END),
                max(CASE provider WHEN 'tvdb' THEN value END), max(CASE provider WHEN 'imdb' THEN value END)
         FROM work_ids WHERE work_id = ?6",
        gone.connection,
        gone.title,
        work,
        episodes,
        seasons,
        into
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
