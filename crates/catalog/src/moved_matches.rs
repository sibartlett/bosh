//! Plex's matches, brought by moving in (moving-in.md#matches): what the
//! works are matched to, and a provider's ids put on one that waits for
//! its match, for it to be fetched by, as a match the owner chose.

use std::collections::HashMap;

use uuid::Uuid;

use crate::collections::Tx;
use crate::local::{add_ids, held_elsewhere, local_artwork};
use crate::matched::{as_read, ids_of, ids_put, kept_apart, merge, owners_copies};
use crate::{Catalog, CatalogError, Unmatched, ids_json, next_seq};

/// What a movie or a show is matched to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchNow {
    /// `provider`, `owners_own` or `unidentified`.
    pub origin: String,
    pub revision: i64,
    /// Its provider ids: (`tmdb`, `949`).
    pub ids: Vec<(String, String)>,
    /// A show's match is the owner's.
    pub by_owner: bool,
    /// It was looked for since it last changed, and waits for the owner.
    pub tried: bool,
    /// A movie's copies, each with whether the owner placed it there.
    pub copies: Vec<(Uuid, bool)>,
}

/// What became of ids put on a work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "one not put isn't to be committed"]
pub enum MatchPut {
    /// They're on this work: the one asked, one of its copies' own, or the
    /// one that had them, which it joined.
    On(Uuid),
    /// Another work has them, and the owner keeps the two apart.
    KeptApart,
    /// The work changed or went meanwhile.
    Stale,
}

impl Catalog {
    /// What `works`, movies and shows, are matched to now; one that's gone
    /// is left out.
    pub async fn matches_now(&self, works: &[Uuid]) -> Result<HashMap<Uuid, MatchNow>, CatalogError> {
        let wanted = ids_json(works);
        let mut read = self.db.read().begin().await?;
        let mut now: HashMap<Uuid, MatchNow> = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.origin, w.revision, w.match_by_owner AS "by_owner!: bool",
                      EXISTS (SELECT 1 FROM match_attempts a WHERE a.work_id = w.id) AS "tried!: bool"
               FROM works w WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))"#,
            wanted
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|r| {
            let now = MatchNow {
                origin: r.origin,
                revision: r.revision,
                by_owner: r.by_owner,
                tried: r.tried,
                ..MatchNow::default()
            };
            (r.id, now)
        })
        .collect();
        let ids = sqlx::query!(
            r#"SELECT work_id AS "work!: Uuid", provider, value FROM work_ids
               WHERE work_id IN (SELECT unhex(value) FROM json_each(?1))"#,
            wanted
        )
        .fetch_all(&mut *read)
        .await?;
        for row in ids {
            if let Some(work) = now.get_mut(&row.work) {
                work.ids.push((row.provider, row.value));
            }
        }
        let copies = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", work_id AS "work!: Uuid", work_by_owner AS "by_owner!: bool" FROM copies
               WHERE work_id IN (SELECT unhex(value) FROM json_each(?1)) AND origin = 'scanned' AND part_of IS NULL"#,
            wanted
        )
        .fetch_all(&mut *read)
        .await?;
        for row in copies {
            if let Some(work) = now.get_mut(&row.work) {
                work.copies.push((row.id, row.by_owner));
            }
        }
        Ok(now)
    }

    /// Puts `ids`, one movie's or show's, on `work`, still at `revision`
    /// and waiting for its match, in place of those it had, as the owner's
    /// choice: matching then fetches it by them. With `copies`, some of a
    /// movie's, whatever it's matched to, those leave it for a work of
    /// their own first, and the rest stay as they are. Where another work
    /// has one of the ids, they join it, unless the owner keeps the two
    /// apart. The caller commits it, with its record, only once it's
    /// [`MatchPut::On`] a work.
    pub async fn put_match(
        &self,
        tx: &mut Tx,
        work: Uuid,
        revision: i64,
        copies: Option<&[Uuid]>,
        ids: &[(String, String)],
    ) -> Result<MatchPut, CatalogError> {
        let now = self.context.now_ms();
        let Some(row) = sqlx::query!("SELECT kind, origin FROM works WHERE id = ?1 AND revision = ?2", work, revision)
            .fetch_optional(&mut **tx)
            .await?
        else {
            return Ok(MatchPut::Stale);
        };
        let mut holder = held_elsewhere(tx, ids, &row.kind, work).await?;
        if let Some(holder) = holder
            && kept_apart(tx, work, holder).await?
        {
            return Ok(MatchPut::KeptApart);
        }
        let seq = next_seq(tx).await?;
        let Some(copies) = copies else {
            if row.origin != "unidentified" {
                return Ok(MatchPut::Stale);
            }
            return self.put_ids(tx, work, &row.kind, holder, ids, seq, now).await.map(MatchPut::On);
        };
        for copy in copies {
            let here =
                sqlx::query_scalar!(r#"SELECT 1 AS "x!: i64" FROM copies WHERE id = ?1 AND work_id = ?2"#, copy, work)
                    .fetch_optional(&mut **tx)
                    .await?;
            if here.is_none() {
                return Ok(MatchPut::Stale);
            }
            let (own, _) = crate::close_calls::apart(tx, &self.context, work, *copy, seq, now).await?;
            holder = Some(self.put_ids(tx, own, &row.kind, holder, ids, seq, now).await?);
        }
        Ok(holder.map_or(MatchPut::Stale, MatchPut::On))
    }

    /// Takes the ids of `works`, movies and shows (their seasons' and
    /// episodes' too), for another work to have them: each is to be matched
    /// to something else next, which gives it its own. Its details stay.
    pub async fn free_ids(&self, tx: &mut Tx, works: &[Uuid]) -> Result<(), CatalogError> {
        for work in works {
            sqlx::query!("DELETE FROM work_ids WHERE work_id IN (SELECT id FROM works WHERE root_id = ?1)", work)
                .execute(&mut **tx)
                .await?;
            let seq = next_seq(tx).await?;
            sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", work, seq)
                .execute(&mut **tx)
                .await?;
        }
        Ok(())
    }

    /// `ids` on `work`, waiting for its match, or `work` in `holder`, which
    /// has one of them: the work they're on.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    async fn put_ids(
        &self,
        tx: &mut Tx,
        work: Uuid,
        kind: &str,
        holder: Option<Uuid>,
        ids: &[(String, String)],
        seq: i64,
        now: i64,
    ) -> Result<Uuid, CatalogError> {
        owners_copies(tx, work).await?;
        crate::close_calls::forget(tx, work).await?;
        sqlx::query!("DELETE FROM work_ids WHERE work_id = ?1", work).execute(&mut **tx).await?;
        if let Some(holder) = holder {
            merge(tx, work, holder, seq, now).await?;
            // Waiting too, it's looked for by those it lacks as well.
            let waits = sqlx::query_scalar!(
                r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1 AND origin = 'unidentified'"#,
                holder
            )
            .fetch_optional(&mut **tx)
            .await?;
            if waits.is_some() {
                let has = ids_of(tx, holder).await?;
                let lacks: Vec<_> = ids.iter().filter(|(p, _)| !has.iter().any(|(h, _)| h == p)).cloned().collect();
                sqlx::query!("DELETE FROM match_attempts WHERE work_id = ?1", holder).execute(&mut **tx).await?;
                add_ids(tx, holder, kind, &lacks, seq).await?;
            }
            local_artwork(tx, &self.context, holder).await?;
            return Ok(holder);
        }
        // Looked for by its name before: by its ids now.
        sqlx::query!("DELETE FROM match_attempts WHERE work_id = ?1", work).execute(&mut **tx).await?;
        add_ids(tx, work, kind, ids, seq).await?;
        Ok(work)
    }

    /// Takes back the ids moving in put on `work` ([`Self::put_match`]),
    /// still waiting for its match, that its provider doesn't know, so it's
    /// looked for by its name: the provider's own id first,
    /// leaving any others; then those, and the match is no longer the
    /// owner's. Whether it had any to take back: ids from its files' names
    /// or an NFO are no move's, and stay for the owner to look at.
    pub async fn take_back_ids(&self, work: &Unmatched, provider: &str) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        if work.ids.is_empty() || !ids_put(&mut tx, work.id).await? || !as_read(&mut tx, work).await? {
            return Ok(false);
        }
        let has = |provider: &str| work.ids.iter().any(|(p, _)| p == provider);
        // A movie isn't looked up by TheTVDB's.
        let others = has("imdb") || (work.kind == "show" && has("tvdb"));
        if has(provider) && others {
            sqlx::query!("DELETE FROM work_ids WHERE work_id = ?1 AND provider = ?2", work.id, provider)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query!("DELETE FROM work_ids WHERE work_id = ?1", work.id).execute(&mut *tx).await?;
            sqlx::query!("UPDATE copies SET work_by_owner = 0 WHERE work_id = ?1 AND origin = 'scanned'", work.id)
                .execute(&mut *tx)
                .await?;
            sqlx::query!("UPDATE works SET match_by_owner = 0 WHERE id = ?1", work.id).execute(&mut *tx).await?;
        }
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", work.id, seq)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }
}
