//! Requests as their works merge (automation.md#phase-7-requests-through-radarr-and-sonarr,
//! "A work merged"): each goes to the work its own became, placed in its
//! library there. One that meets its profile's own of that work becomes
//! one request with it, on whichever connection still takes it, and what
//! that connection wasn't asked for yet is kept to send
//! ([`crate::Catalog::requests_to_send`]).

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::CatalogError;
use crate::requested::{Asked, place};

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
    coming_since: Option<i64>,
}

/// Two requests of one profile into one library, about to be one.
struct Meeting {
    kept: Merging,
    gone: Merging,
}

impl Meeting {
    /// Sent through different connections.
    fn apart(&self) -> bool {
        self.kept.connection != self.gone.connection
    }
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
    let mut meeting = Vec::new();
    for request in moving {
        match there.iter().position(|o| (o.profile, o.library) == (request.profile, request.library)) {
            Some(at) => {
                let own = there.swap_remove(at);
                // The one already there stays, unless only the other's
                // connection is left to get anything.
                let (kept, gone) = if request.connected && !own.connected { (request, own) } else { (own, request) };
                meeting.push(Meeting { kept, gone });
            }
            None => {
                sqlx::query!("UPDATE requests SET work_id = ?2, seq = ?3 WHERE id = ?1", request.id, into, seq)
                    .execute(&mut **tx)
                    .await?;
                place(tx, into, request.library).await?;
            }
        }
    }
    // Those leaving their connection, known before any does: a want one of
    // them shares with a request that stays there stays too.
    let leaving = crate::ids_json(meeting.iter().filter(|m| m.apart()).map(|m| &m.gone.id));
    for pair in &meeting {
        fold(tx, pair, into, &leaving, seq, now).await?;
    }
    Ok(())
}

/// The requests of `work`, the first made first.
async fn requests_of(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<Vec<Merging>, CatalogError> {
    let rows = sqlx::query!(
        r#"SELECT r.id AS "id!: Uuid", r.profile_id AS "profile!: Uuid", r.library_id AS "library!: Uuid",
                  r.connection_id AS "connection!: Uuid", r.title_id, r.episodes, r.seasons, r.coming_since,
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
            coming_since: r.coming_since,
        })
        .collect())
}

/// Makes one request of `pair`, of `into`: the kept one asks for what
/// either did, with both's wants, and the other goes.
async fn fold(
    tx: &mut Transaction<'static, Sqlite>,
    pair: &Meeting,
    into: Uuid,
    leaving: &str,
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    let Meeting { kept, gone } = pair;
    let mut moved = false;
    if pair.apart() {
        if gone.connected {
            release(tx, gone, into).await?;
        }
        moved = move_wants(tx, pair, leaving, seq, now).await?;
    } else {
        sqlx::query!("UPDATE requests_to_send SET request_id = ?2 WHERE request_id = ?1", gone.id, kept.id)
            .execute(&mut **tx)
            .await?;
    }
    // Its wants are the kept one's too, but those of what that wants
    // already, which go with it (`requests_wants_go`).
    sqlx::query!(
        "INSERT OR IGNORE INTO want_requests (want_id, request_id)
         SELECT w.id, ?2 FROM want_requests v JOIN wants w ON w.id = v.want_id
         WHERE v.request_id = ?1
           AND (w.state IN ('met', 'missed') OR NOT EXISTS (
                SELECT 1 FROM want_requests k JOIN wants o ON o.id = k.want_id
                WHERE k.request_id = ?2 AND o.work_id = w.work_id AND o.state NOT IN ('met', 'missed')))",
        gone.id,
        kept.id
    )
    .execute(&mut **tx)
    .await?;
    let unsent = gone.asked.beyond(&kept.asked);
    // A film the kept one was sent for is asked for already; a show's
    // wants moved may be of episodes it wasn't.
    if pair.apart() && (!unsent.is_empty() || (moved && !is_movie(tx, into).await?)) {
        let (episodes, seasons) = unsent.stored();
        let seasons = seasons.unwrap_or_else(|| "[]".to_owned());
        sqlx::query!(
            "INSERT INTO requests_to_send (request_id, episodes, seasons) VALUES (?1, ?2, ?3)",
            kept.id,
            episodes,
            seasons
        )
        .execute(&mut **tx)
        .await?;
    }
    // First, so the kept one can take its place (`requests_one`).
    sqlx::query!("DELETE FROM requests WHERE id = ?1", gone.id).execute(&mut **tx).await?;
    let (episodes, seasons) = kept.asked.with(&gone.asked).stored();
    let coming_since = kept.coming_since.into_iter().chain(gone.coming_since).min();
    let title = kept.title.or(gone.title.filter(|_| !pair.apart()));
    sqlx::query!(
        "UPDATE requests SET work_id = ?2, episodes = ?3, seasons = ?4, coming_since = ?5, title_id = ?6, seq = ?7
         WHERE id = ?1",
        kept.id,
        into,
        episodes,
        seasons,
        coming_since,
        title,
        seq
    )
    .execute(&mut **tx)
    .await?;
    place(tx, into, kept.library).await
}

/// Keeps `gone` to be taken back through its own connection, by the ids of
/// `into`, which has its work's now.
async fn release(tx: &mut Transaction<'static, Sqlite>, gone: &Merging, into: Uuid) -> Result<(), CatalogError> {
    let (episodes, seasons) = gone.asked.stored();
    sqlx::query!(
        "INSERT INTO requests_released (connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb)
         SELECT ?1, ?2, ?3, ?4, ?5, max(CASE provider WHEN 'tmdb' THEN value END),
                max(CASE provider WHEN 'tvdb' THEN value END), max(CASE provider WHEN 'imdb' THEN value END)
         FROM work_ids WHERE work_id = ?3",
        gone.connection,
        gone.title,
        into,
        episodes,
        seasons
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The open wants of the request going that its connection was getting,
/// and the kept one doesn't want already, are the kept one's connection's
/// to get, from the start. One shared with a request staying there
/// (not among `leaving`) is left to it. Whether any moved.
async fn move_wants(
    tx: &mut Transaction<'static, Sqlite>,
    pair: &Meeting,
    leaving: &str,
    seq: i64,
    now: i64,
) -> Result<bool, CatalogError> {
    let Meeting { kept, gone } = pair;
    let done = sqlx::query!(
        "UPDATE wants SET rule_id = ?4, state = 'wanted', note = NULL, progress = NULL, done_at = NULL, ended = NULL,
                          since = ?6, seq = ?7
         WHERE id IN (SELECT want_id FROM want_requests WHERE request_id = ?1)
           AND rule_id = ?3 AND state NOT IN ('met', 'missed')
           AND NOT EXISTS (SELECT 1 FROM want_requests k JOIN wants o ON o.id = k.want_id
                           WHERE k.request_id = ?2 AND o.work_id = wants.work_id
                             AND o.state NOT IN ('met', 'missed'))
           AND NOT EXISTS (SELECT 1 FROM want_requests a JOIN requests b ON b.id = a.request_id
                           JOIN connections c ON c.id = b.connection_id
                           WHERE a.want_id = wants.id AND b.connection_id = ?3
                             AND b.id NOT IN (SELECT unhex(value) FROM json_each(?5)))",
        gone.id,
        kept.id,
        gone.connection,
        kept.connection,
        leaving,
        now,
        seq
    )
    .execute(&mut **tx)
    .await?;
    Ok(done.rows_affected() > 0)
}

async fn is_movie(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<bool, CatalogError> {
    let kind = sqlx::query_scalar!("SELECT kind FROM works WHERE id = ?1", work).fetch_one(&mut **tx).await?;
    Ok(kind == "movie")
}
