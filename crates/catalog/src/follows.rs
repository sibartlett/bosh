//! Manual choices override every automatic reason to follow a show.
//! The show_follows view also supplies Coming soon and episode arrivals.
use std::collections::HashSet;
use uuid::Uuid;

use crate::home_rows::LATELY_MS;
use crate::watched::{DataField, PeopleChange, next_seq};
use crate::{Catalog, CatalogError, ids_json};

impl Catalog {
    /// Which of these shows the profile currently follows.
    pub async fn followed_shows(&self, profile: Uuid, shows: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        if shows.is_empty() {
            return Ok(HashSet::new());
        }
        let ids = ids_json(shows);
        let since = self.context.now_ms() - LATELY_MS;
        Ok(sqlx::query_scalar!(
            r#"SELECT DISTINCT show AS "show!: Uuid" FROM show_follows
               WHERE profile = ?1 AND (watched_at IS NULL OR watched_at >= ?2)
                 AND show IN (SELECT unhex(value) FROM json_each(?3))"#,
            profile,
            since,
            ids
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .collect())
    }

    pub async fn follows_show(&self, profile: Uuid, show: Uuid) -> Result<bool, CatalogError> {
        Ok(self.followed_shows(profile, &[show]).await?.contains(&show))
    }

    /// Keep an explicit choice even if the automatic rule agrees today. No
    /// choice leaves it to the automatic rules again. Gives the choice there
    /// was, or `None` for no such work.
    pub async fn set_following(
        &self,
        profile: Uuid,
        show: Uuid,
        follow: Option<bool>,
    ) -> Result<Option<Option<bool>>, CatalogError> {
        let mut tx = self.db.write().await?;
        let Some(row) = sqlx::query!(
            r#"SELECT w.kind, s.following AS "following?: bool" FROM works w
               LEFT JOIN work_states s ON s.work_id = w.id AND s.profile_id = ?1 WHERE w.id = ?2"#,
            profile,
            show
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
        if row.kind != "show" {
            return Err(crate::invalid("work", "catalog.invalid.notShow"));
        }
        if row.following != follow {
            let seq = next_seq(&mut tx, profile).await?;
            sqlx::query!(
                "INSERT INTO work_states (profile_id, work_id, following, seq) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (profile_id, work_id) DO UPDATE SET following = excluded.following, seq = excluded.seq",
                profile,
                show,
                follow,
                seq
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            self.changed(PeopleChange::one(profile, show, seq, vec![DataField::Following]));
        }
        Ok(Some(row.following))
    }
}

/// How old a copy moved from another work may be and still be news of the
/// work it's moved to: a new file is often matched just after its scan, and
/// a wrong match put right a year later brings nothing new.
const NEWS_FOR: i64 = 24 * 60 * 60 * 1000;

/// `work`, a movie or an episode, plays in `library` now, its row there not
/// yet brought up to date; `fresh` when that row said nothing played. Tells
/// its followers and the lists it's in when it's the first time: never of a
/// share that came back, a file that returned or one replaced by another
/// copy, nor of old copies merged into it. Which of the other libraries that
/// had it a profile sees is the notification worker's to check.
pub(crate) async fn playable(
    tx: &mut sqlx::SqliteConnection,
    work: Uuid,
    kind: &str,
    root: Uuid,
    library: Uuid,
    fresh: bool,
    now: i64,
) -> Result<(), CatalogError> {
    if fresh {
        let news_from = now - NEWS_FOR;
        // Hidden copies count: a file replaced is kept a day.
        let had = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM arrived_copies WHERE work_id = ?1 AND library_id = ?2
                                  AND (arrived_as = work_id OR added < ?3)) AS "had!: bool""#,
            work,
            library,
            news_from
        )
        .fetch_one(&mut *tx)
        .await?;
        if !had {
            if kind == "episode" {
                episode_arrived(tx, root, work, library, false, now).await?;
            }
            listed_arrived(tx, root, root, library, now).await?;
        }
    }
    sqlx::query!(
        "UPDATE copies SET arrived_as = work_id WHERE work_id = ?1 AND arrived_as IS NOT work_id
             AND id IN (SELECT p.copy_id FROM copy_parts p JOIN files f ON f.id = p.file_id
                        JOIN locations l ON l.id = f.location_id
                        WHERE p.copy_id = copies.id AND l.library_id = ?2)",
        work,
        library
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// `work`, a season or an episode, is about to move whole to the show
/// `root`, playing already: its new episodes are news of that show too.
pub(crate) async fn moving(
    tx: &mut sqlx::SqliteConnection,
    work: Uuid,
    root: Uuid,
    now: i64,
) -> Result<(), CatalogError> {
    let news_from = now - NEWS_FOR;
    let from = sqlx::query_scalar!(r#"SELECT root_id AS "root!: Uuid" FROM works WHERE id = ?1"#, work)
        .fetch_one(&mut *tx)
        .await?;
    if from == root {
        return Ok(());
    }
    // New ones offline just now arrive as the show's once they're back.
    sqlx::query!(
        "UPDATE copies SET arrived_as = NULL WHERE added >= ?2
             AND work_id IN (SELECT id FROM works WHERE (id = ?1 OR parent_id = ?1) AND kind = 'episode')
             AND NOT EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = copies.work_id AND lw.reachable > 0)",
        work,
        news_from
    )
    .execute(&mut *tx)
    .await?;
    let new = sqlx::query!(
        r#"SELECT w.id AS "episode!: Uuid", lw.library_id AS "library!: Uuid"
           FROM works w JOIN library_works lw ON lw.work_id = w.id AND lw.reachable > 0
           WHERE (w.id = ?1 OR w.parent_id = ?1) AND w.kind = 'episode'
             AND NOT EXISTS (SELECT 1 FROM arrived_copies a WHERE a.work_id = w.id
                             AND a.library_id = lw.library_id AND a.added < ?2)"#,
        work,
        news_from
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in new {
        episode_arrived(tx, root, row.episode, row.library, true, now).await?;
        listed_arrived(tx, root, from, row.library, now).await?;
    }
    Ok(())
}

/// Capture followers when the first playable copy arrives in a library, or
/// (`moved`) in the show. None told of it lately, or of the episode its
/// file was before.
async fn episode_arrived(
    tx: &mut sqlx::SqliteConnection,
    show: Uuid,
    episode: Uuid,
    library: Uuid,
    moved: bool,
    now: i64,
) -> Result<(), CatalogError> {
    let since = now - LATELY_MS;
    let news_from = now - NEWS_FOR;
    let told = episode.to_string();
    sqlx::query!(
        "INSERT INTO notification_events (profile, kind, subject, since, detail)
         SELECT DISTINCT f.profile, 'new_episodes', ?1, ?4,
             json_array(hex(?2), hex(?3), json((SELECT json_group_array(DISTINCT hex(a.library_id))
                 FROM arrived_copies a WHERE a.work_id = ?2 AND a.library_id <> ?3
                     AND (a.added < ?6 OR a.arrived_as = a.work_id AND NOT ?7))))
         FROM show_follows f JOIN profiles p ON p.id = f.profile
         WHERE f.show = ?1 AND (f.watched_at IS NULL OR f.watched_at >= ?5)
             AND NOT EXISTS (SELECT 1 FROM notifications n WHERE n.profile = f.profile AND n.kind = 'new_episodes'
                             AND n.changed >= ?6 AND (instr(n.detail, ?8)
                                 OR EXISTS (SELECT 1 FROM arrived_copies a WHERE a.work_id = ?2
                                            AND instr(upper(replace(n.detail, '-', '')), hex(a.arrived_as)))))",
        show,
        episode,
        library,
        now,
        since,
        news_from,
        moved,
        told
    )
    .execute(tx)
    .await?;
    Ok(())
}

/// Tell the lists `work`, a movie or a show, is in once it's first there to
/// watch in `library`: a show with its first episode. None told of it
/// lately, or of `from`, the show its episode comes from.
async fn listed_arrived(
    tx: &mut sqlx::SqliteConnection,
    work: Uuid,
    from: Uuid,
    library: Uuid,
    now: i64,
) -> Result<(), CatalogError> {
    let news_from = now - NEWS_FOR;
    sqlx::query!(
        "WITH had AS (SELECT DISTINCT a.library_id FROM works w JOIN arrived_copies a ON a.work_id = w.id
                      WHERE w.root_id = ?1 AND (a.arrived_as = a.work_id OR a.added < ?4))
         INSERT INTO notification_events (profile, kind, subject, since, detail)
         SELECT s.profile_id, 'list_available', ?1, ?3, (SELECT json_group_array(hex(library_id)) FROM had)
         FROM work_states s
         WHERE s.work_id = ?1 AND s.listed IS NOT NULL AND ?2 NOT IN (SELECT library_id FROM had)
             AND NOT EXISTS (SELECT 1 FROM notifications n WHERE n.profile = s.profile_id
                             AND n.kind = 'list_available' AND n.subject IN (?1, ?5) AND n.changed >= ?4)",
        work,
        library,
        now,
        news_from,
        from
    )
    .execute(tx)
    .await?;
    Ok(())
}

/// What people were told of `from`, or are about to be, is about `into`
/// now: the same work.
pub(crate) async fn merged(tx: &mut sqlx::SqliteConnection, from: Uuid, into: Uuid) -> Result<(), CatalogError> {
    sqlx::query!("UPDATE notifications SET subject = ?2 WHERE subject = ?1", from, into).execute(&mut *tx).await?;
    sqlx::query!("UPDATE notification_events SET subject = ?2 WHERE subject = ?1", from, into)
        .execute(&mut *tx)
        .await?;
    // The episodes a story or an event counts are in its detail: as text in
    // the one, in hex in the other.
    let (old, new) = (from.to_string(), into.to_string());
    sqlx::query!(
        "UPDATE notifications SET detail = replace(detail, ?1, ?2) WHERE kind = 'new_episodes' AND instr(detail, ?1)",
        old,
        new
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE notification_events SET detail = replace(detail, hex(?1), hex(?2))
         WHERE kind = 'new_episodes' AND instr(detail, hex(?1))",
        from,
        into
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}
