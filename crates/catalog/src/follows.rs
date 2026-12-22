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

/// Capture followers when the first playable copy arrives in a library.
/// Only the worker knows which previous libraries each profile can see.
pub(crate) async fn episode_arrived(
    tx: &mut sqlx::SqliteConnection,
    show: Uuid,
    episode: Uuid,
    library: Uuid,
    now: i64,
) -> Result<(), CatalogError> {
    let since = now - LATELY_MS;
    sqlx::query!(
        "INSERT INTO notification_events (profile, kind, subject, since, detail)
         SELECT DISTINCT f.profile, 'new_episodes', ?1, ?4,
             json_array(hex(?2), hex(?3), json((SELECT json_group_array(hex(library_id))
                 FROM library_works WHERE work_id = ?2 AND copies > 0)))
         FROM show_follows f JOIN profiles p ON p.id = f.profile
         WHERE f.show = ?1 AND (f.watched_at IS NULL OR f.watched_at >= ?5)",
        show,
        episode,
        library,
        now,
        since
    )
    .execute(tx)
    .await?;
    Ok(())
}
