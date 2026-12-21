//! What fetching artwork writes (catalog.md#artwork): the chosen picture
//! of each kind, once fetched, is in the blob store, and its row refers to
//! it as `blob:<sha256>` (ops.md#the-data-folder) with its width and
//! height. One that couldn't be fetched is tried again later, waiting
//! longer each time, as a file that couldn't be probed is.
//!
//! The picture is fetched outside a transaction, so each write checks the
//! row is as it was read: one replaced meanwhile (the work matched again)
//! keeps nothing of the old address.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use uuid::Uuid;

use crate::{Catalog, CatalogError, next_seq};

/// How long a picture that couldn't be fetched waits before it's tried
/// again; each time after, twice as long, up to [`FETCH_AGAIN_AT_MOST`].
pub const FETCH_AGAIN_FIRST: Duration = Duration::from_secs(5 * 60);
pub const FETCH_AGAIN_AT_MOST: Duration = Duration::from_secs(24 * 60 * 60);
/// How long one that won't be fetched by trying again soon waits: the
/// provider doesn't have it, or what it gave isn't a picture.
pub const FETCH_AGAIN_FOR_GOOD: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The rank of a provider's picture shown that the provider no longer
/// lists: last, kept until its best takes over, then gone; kept for good
/// when the provider lists none of its kind. Those listed are ranked from
/// 0 within their kind, the best first.
pub(crate) const UNLISTED: i64 = i64::MAX;
/// The most of a failed fetch's reason kept, in bytes.
pub const FETCH_ERROR_AT_MOST: usize = 1024;
/// The works in each library whose posters are fetched first, by when they
/// arrived and by title ([`Catalog::artwork_shown_first_past`]): a wide
/// window's first screen of a grid, and a Home row.
pub const SHOWN_FIRST: u32 = 48;

/// What a picture is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArtworkOwner {
    Work(Uuid),
    /// A box set's own picture (catalog.md#box-sets).
    BoxSet(Uuid),
}

impl std::fmt::Display for ArtworkOwner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Work(id) => write!(f, "work {id}"),
            Self::BoxSet(id) => write!(f, "box set {id}"),
        }
    }
}

/// A chosen picture to fetch, as it was when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToFetch {
    pub id: Uuid,
    pub owner: ArtworkOwner,
    /// `poster`, `backdrop`…
    pub kind: String,
    pub url: String,
}

/// A work's chosen picture of a kind, in the blob store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub kind: String,
    /// Its SHA-256, in lowercase hex.
    pub hash: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// A logo's tone, `light` or `dark`, once it's read.
    pub tone: Option<String>,
}

/// What [`Catalog::fetch_later`] wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Later {
    /// How many times in a row the picture couldn't be fetched; 0 when its
    /// row changed or went since it was read, and nothing was written.
    pub tries: u32,
    /// Another of the work's pictures shows in its place (one fetched
    /// already took over from it), or nothing does where it showed: pages
    /// showing the work are to be told.
    pub shown_changed: bool,
}

/// A work's chosen picture of a kind, and whether it's here to show.
#[derive(PartialEq)]
struct ChosenNow {
    id: Uuid,
    fetched: bool,
}

/// A logo kept without its tone ([`Catalog::logos_without_tone`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toneless {
    pub id: Uuid,
    /// The work it's of; none for a box set's.
    pub work: Option<Uuid>,
    /// Its blob's SHA-256.
    pub hash: String,
}

/// How long a picture that couldn't be fetched `tries` times in a row
/// waits before the next try.
pub fn fetch_again_after(tries: u32) -> Duration {
    let doublings = tries.saturating_sub(1).min(16);
    FETCH_AGAIN_FIRST.saturating_mul(1 << doublings).min(FETCH_AGAIN_AT_MOST)
}

/// `blob:<sha256>`, as the database keeps a picture.
pub(crate) fn blob_of(hash: &str) -> String {
    format!("blob:{hash}")
}

/// The hash in a `blob:<sha256>`; `None` for anything else.
pub(crate) fn hash_of(blob: &str) -> Option<&str> {
    blob.strip_prefix("blob:")
}

impl Catalog {
    /// Chosen pictures with an address and nothing fetched, and the
    /// provider's best of a kind where another of its pictures is shown,
    /// the first `limit` in the order they're fetched (catalog.md#artwork):
    /// what's seen first, first, by each picture's tier (top-level works'
    /// posters, their other kinds, posters of what holds others, their
    /// other kinds, the rest), then in the order of their ids. None in
    /// `except`, and none waiting to be tried again
    /// ([`Catalog::fetch_later`]); a wait longer than any it could be was
    /// set by a clock since put back, and is over.
    ///
    /// There's no cursor: what's fetched leaves the list, so a run reads
    /// each page from the top, and a poster recorded meanwhile comes ahead
    /// of the stills still to fetch. The run passes in `except` what it
    /// read and didn't fetch (it failed, or changed meanwhile), so none is
    /// read twice in it.
    pub async fn artwork_to_fetch(&self, except: &[Uuid], limit: u32) -> Result<Vec<ToFetch>, CatalogError> {
        self.artwork_to_fetch_past(except, &[], limit).await
    }

    /// How many chosen pictures not fetched yet are on the servers `hosts`
    /// names: those a run passes over while they're down.
    pub async fn artwork_waiting_on(&self, hosts: &[String]) -> Result<u64, CatalogError> {
        if hosts.is_empty() {
            return Ok(0);
        }
        let now = self.context.now_ms();
        let longest = context::ms(FETCH_AGAIN_FOR_GOOD + FETCH_AGAIN_AT_MOST);
        let hosts = host_patterns(hosts);
        // Those due now, as `artwork_to_fetch_past` would read them.
        let n = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM artwork
               WHERE chosen = 1 AND blob IS NULL AND url IS NOT NULL
                 AND (fetch_retry_at IS NULL OR fetch_retry_at <= ?2 OR fetch_retry_at > ?2 + ?3)
                 AND EXISTS (SELECT 1 FROM json_each(?1) h WHERE url LIKE h.value ESCAPE '\')"#,
            hosts,
            now,
            longest
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// [`Catalog::artwork_to_fetch`], passing over pictures on the servers
    /// `hosts` names (those taken as down), so the others' come.
    pub async fn artwork_to_fetch_past(
        &self,
        except: &[Uuid],
        hosts: &[String],
        limit: u32,
    ) -> Result<Vec<ToFetch>, CatalogError> {
        let now = self.context.now_ms();
        // The longest wait, and a day for the clock's corrections.
        let longest = context::ms(FETCH_AGAIN_FOR_GOOD + FETCH_AGAIN_AT_MOST);
        let limit = i64::from(limit);
        let except = crate::ids_json(except);
        let hosts = host_patterns(hosts);
        // The chosen, read in order by their own index (`artwork_to_fetch`),
        // passing over those waiting in the index alone; and the
        // provider's best where one of its others is chosen and shown, or
        // chosen and no longer listed: fetched first, it takes over then
        // ([`Catalog::artwork_fetched`]). The best of a kind is ranked 0, so
        // only the few shown that aren't are read, by their own index
        // (`artwork_to_take_over`), not every one shown. Each keeps its
        // first page, and the two are put in order.
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", work_id AS "work?: Uuid", box_set_id AS "box_set?: Uuid", kind AS "kind!",
                      url AS "url!" FROM (
                   SELECT * FROM (
                       SELECT id, work_id, box_set_id, kind, url, fetch_tier FROM artwork
                       WHERE chosen = 1 AND blob IS NULL AND url IS NOT NULL
                         AND (fetch_retry_at IS NULL OR fetch_retry_at <= ?1 OR fetch_retry_at > ?1 + ?4)
                         AND id NOT IN (SELECT unhex(value) FROM json_each(?2))
                         AND NOT EXISTS (SELECT 1 FROM json_each(?6) h WHERE url LIKE h.value ESCAPE '\')
                       ORDER BY fetch_tier, id LIMIT ?3)
                   UNION ALL
                   SELECT * FROM (
                       SELECT b.id, b.work_id, b.box_set_id, b.kind, b.url, b.fetch_tier FROM artwork c
                       JOIN artwork b ON b.id = (SELECT x.id FROM artwork x
                                                 WHERE x.work_id IS c.work_id AND x.box_set_id IS c.box_set_id
                                                   AND x.kind = c.kind
                                                   AND x.source = 'provider'
                                                 ORDER BY x.rank, x.id LIMIT 1)
                       WHERE c.chosen = 1 AND c.source = 'provider' AND c.rank != 0
                         AND (c.blob IS NOT NULL OR c.rank = ?5)
                         AND b.chosen = 0 AND b.blob IS NULL AND b.url IS NOT NULL
                         AND (b.fetch_retry_at IS NULL OR b.fetch_retry_at <= ?1 OR b.fetch_retry_at > ?1 + ?4)
                         AND b.id NOT IN (SELECT unhex(value) FROM json_each(?2))
                         AND NOT EXISTS (SELECT 1 FROM json_each(?6) h WHERE b.url LIKE h.value ESCAPE '\')
                       ORDER BY b.fetch_tier, b.id LIMIT ?3))
               ORDER BY fetch_tier, id LIMIT ?3"#,
            now,
            except,
            limit,
            longest,
            UNLISTED,
            hosts
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let owner = match (r.work, r.box_set) {
                    (Some(work), _) => ArtworkOwner::Work(work),
                    (None, Some(set)) => ArtworkOwner::BoxSet(set),
                    (None, None) => return None,
                };
                Some(ToFetch { id: r.id, owner, kind: r.kind, url: r.url })
            })
            .collect())
    }

    /// Of the pictures [`Catalog::artwork_to_fetch_past`] reads, the
    /// chosen posters (and squares) of the works Home and library pages
    /// show first: in each library, the [`SHOWN_FIRST`] latest to arrive
    /// (Home's Recently Added) and the first [`SHOWN_FIRST`] by title (a
    /// library's grid). A run fetches these ahead of the rest of the first
    /// tier (catalog.md#artwork).
    pub async fn artwork_shown_first_past(
        &self,
        except: &[Uuid],
        hosts: &[String],
        limit: u32,
    ) -> Result<Vec<ToFetch>, CatalogError> {
        let now = self.context.now_ms();
        let longest = context::ms(FETCH_AGAIN_FOR_GOOD + FETCH_AGAIN_AT_MOST);
        let limit = i64::from(limit);
        let except = crate::ids_json(except);
        let hosts = host_patterns(hosts);
        let shown = i64::from(SHOWN_FIRST);
        // Each library's top-level works only, by their own index
        // (`library_works_by_parent`): never an episode.
        let rows = sqlx::query!(
            r#"WITH top AS MATERIALIZED (
                   SELECT lw.library_id, lw.work_id, lw.added, lower(w.sort_title) AS title
                   FROM library_works lw JOIN works w ON w.id = lw.work_id
                   WHERE lw.parent_id IS NULL
               ), shown AS (
                   SELECT work_id FROM (
                       SELECT work_id, ROW_NUMBER() OVER (PARTITION BY library_id
                                                          ORDER BY added DESC, work_id DESC) AS n
                       FROM top WHERE added IS NOT NULL)
                   WHERE n <= ?5
                   UNION
                   SELECT work_id FROM (
                       SELECT work_id, ROW_NUMBER() OVER (PARTITION BY library_id ORDER BY title, work_id) AS n
                       FROM top)
                   WHERE n <= ?5
               )
               SELECT a.id AS "id!: Uuid", a.work_id AS "work!: Uuid", a.kind AS "kind!", a.url AS "url!"
               FROM shown s JOIN artwork a ON a.work_id = s.work_id
               WHERE a.kind IN ('poster', 'square') AND a.chosen = 1 AND a.blob IS NULL AND a.url IS NOT NULL
                 AND (a.fetch_retry_at IS NULL OR a.fetch_retry_at <= ?1 OR a.fetch_retry_at > ?1 + ?4)
                 AND a.id NOT IN (SELECT unhex(value) FROM json_each(?2))
                 AND NOT EXISTS (SELECT 1 FROM json_each(?6) h WHERE a.url LIKE h.value ESCAPE '\')
               ORDER BY a.fetch_tier, a.id LIMIT ?3"#,
            now,
            except,
            limit,
            longest,
            shown,
            hosts
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| ToFetch { id: r.id, owner: ArtworkOwner::Work(r.work), kind: r.kind, url: r.url })
            .collect())
    }

    /// `picture` was fetched into the blob store as `hash`, a logo with
    /// its `tone` read (`light` or `dark`), by which a provider's logos are
    /// ranked again before the best takes over. `false`, writing nothing,
    /// when the row changed or went since it was read.
    pub async fn artwork_fetched(
        &self,
        picture: &ToFetch,
        hash: &str,
        width: Option<u32>,
        height: Option<u32>,
        tone: Option<&str>,
    ) -> Result<bool, CatalogError> {
        let blob = blob_of(hash);
        let (width, height) = (width.map(i64::from), height.map(i64::from));
        let mut tx = self.db.write().await?;
        let written = sqlx::query!(
            "UPDATE artwork SET blob = ?3, width = ?4, height = ?5, tone = ?6, fetch_tries = 0, fetch_retry_at = NULL,
                 fetch_error = NULL
             WHERE id = ?1 AND url = ?2 AND blob IS NULL",
            picture.id,
            picture.url,
            blob,
            width,
            height,
            tone
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if written == 0 {
            return Ok(false);
        }
        // The provider's best takes over from another of its pictures,
        // now that it's here to show (catalog.md#artwork); an owner's,
        // local or the file's own choice stays.
        let ArtworkOwner::Work(work) = picture.owner else {
            // A box set's own picture: what's listed is what's shown.
            if let ArtworkOwner::BoxSet(set) = picture.owner {
                let seq = next_seq(&mut tx).await?;
                sqlx::query!("UPDATE box_sets SET seq = ?2 WHERE id = ?1", set, seq).execute(&mut *tx).await?;
            }
            tx.commit().await?;
            return Ok(true);
        };
        if tone.is_some() {
            crate::matched::rank_logos(&mut tx, work, self.context.now_ms()).await?;
        }
        take_over(&mut tx, work, &picture.kind).await?;
        drop_unlisted(&mut tx, work).await?;
        // Its listings show the picture now: the work is read again.
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE works SET seq = ?2 WHERE id = ?1", work, seq).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// `picture` couldn't be fetched, for `error`: it isn't tried again for
    /// [`fetch_again_after`] its tries in a row, or for
    /// [`FETCH_AGAIN_FOR_GOOD`] when trying soon won't help. A provider's
    /// picture that won't come soon makes way for the next of its kind.
    pub async fn fetch_later(&self, picture: &ToFetch, error: &str, for_good: bool) -> Result<Later, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(tries) = sqlx::query_scalar!(
            r#"SELECT fetch_tries AS "tries!: i64" FROM artwork WHERE id = ?1 AND url = ?2 AND blob IS NULL"#,
            picture.id,
            picture.url
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(Later::default());
        };
        let tries = u32::try_from(tries).unwrap_or(u32::MAX).saturating_add(1);
        let wait = if for_good { FETCH_AGAIN_FOR_GOOD } else { fetch_again_after(tries) };
        let at = now.saturating_add(context::ms(wait));
        let error = cut(error, FETCH_ERROR_AT_MOST);
        let stored = i64::from(tries);
        sqlx::query!(
            "UPDATE artwork SET fetch_tries = ?2, fetch_retry_at = ?3, fetch_error = ?4 WHERE id = ?1",
            picture.id,
            stored,
            at,
            error
        )
        .execute(&mut *tx)
        .await?;
        // A provider's picture that won't come soon makes way for the next
        // of its kind (a logo's, of its tier, once it failed for good),
        // chosen in its place if it was chosen and not here.
        let mut shown_changed = false;
        if !for_good {
            // Passing failures never cross the threshold used for ranking.
            tx.commit().await?;
            return Ok(Later { tries, shown_changed });
        }
        if let ArtworkOwner::BoxSet(set) = picture.owner {
            crate::box_sets::rank_set(&mut tx, set, &picture.kind, now).await?;
        }
        if let ArtworkOwner::Work(work) = picture.owner {
            let chosen = || {
                sqlx::query_as!(
                    ChosenNow,
                    r#"SELECT id AS "id!: Uuid", blob IS NOT NULL AS "fetched!: bool" FROM artwork
                       WHERE work_id = ?1 AND kind = ?2 AND chosen = 1"#,
                    work,
                    picture.kind
                )
            };
            let before = chosen().fetch_optional(&mut *tx).await?;
            crate::matched::rank_pictures(&mut tx, work, &picture.kind, now).await?;
            crate::matched::choose_best(&mut tx, work, &picture.kind).await?;
            drop_unlisted(&mut tx, work).await?;
            let after = chosen().fetch_optional(&mut *tx).await?;
            // Another chosen: its listings are read again. Pages showing the
            // work are told when what shows changed with it (a logo fetched
            // before is chosen, say), as when a picture is fetched.
            if after != before {
                let seq = next_seq(&mut tx).await?;
                sqlx::query!("UPDATE works SET seq = ?2 WHERE id = ?1", work, seq).execute(&mut *tx).await?;
                let shown = |chosen: Option<ChosenNow>| chosen.filter(|r| r.fetched).map(|r| r.id);
                shown_changed = shown(after) != shown(before);
            }
        }
        tx.commit().await?;
        Ok(Later { tries, shown_changed })
    }

    /// The chosen picture of `kind` of each of `works` that's been fetched,
    /// by work.
    pub async fn chosen_pictures(&self, works: &[Uuid], kind: &str) -> Result<HashMap<Uuid, Picture>, CatalogError> {
        let [pictures] = self.chosen_pictures_of(works, [kind]).await?;
        Ok(pictures)
    }

    /// [`Catalog::chosen_pictures`] of each of `kinds`, in one query: by
    /// work, for each kind in the order given.
    pub async fn chosen_pictures_of<const N: usize>(
        &self,
        works: &[Uuid],
        kinds: [&str; N],
    ) -> Result<[HashMap<Uuid, Picture>; N], CatalogError> {
        let wanted = crate::ids_json(works);
        let kinds_json = serde_json::Value::from(kinds.to_vec()).to_string();
        let rows = sqlx::query!(
            r#"SELECT work_id AS "work!: Uuid", kind, blob AS "blob!", width, height, tone FROM artwork
               WHERE work_id IN (SELECT unhex(value) FROM json_each(?1))
                 AND kind IN (SELECT value FROM json_each(?2)) AND chosen = 1 AND blob IS NOT NULL"#,
            wanted,
            kinds_json
        )
        .fetch_all(self.db.read())
        .await?;
        let mut by_kind = std::array::from_fn(|_| HashMap::new());
        for r in rows {
            let (Some(hash), Some(at)) = (hash_of(&r.blob), kinds.iter().position(|k| *k == r.kind)) else {
                continue;
            };
            let picture =
                Picture { hash: hash.to_owned(), width: r.width, height: r.height, tone: r.tone, kind: r.kind };
            by_kind[at].insert(r.work, picture);
        }
        Ok(by_kind)
    }

    /// The pictures people uploaded: an owner's choice with no address to
    /// fetch it from again, and a collection's own (uploaded, fetched from
    /// a link, or brought from Plex). Backups keep them (ops.md#backups); the rest
    /// are fetched or read again after a restore.
    pub async fn uploaded_pictures(&self) -> Result<Vec<String>, CatalogError> {
        let blobs = sqlx::query_scalar!(
            r#"SELECT DISTINCT blob AS "blob!" FROM artwork
               WHERE source = 'owner' AND url IS NULL AND blob IS NOT NULL"#
        )
        .fetch_all(self.db.read())
        .await?;
        let mut hashes: Vec<String> = blobs.iter().filter_map(|blob| hash_of(blob).map(str::to_owned)).collect();
        hashes.extend(self.collection_uploads().await?);
        hashes.sort_unstable();
        hashes.dedup();
        Ok(hashes)
    }

    /// Logos kept without a tone, after `after` in the order of their ids,
    /// `limit` at most: read by the artwork job from their blobs, never
    /// fetched again for it (catalog.md#artwork).
    pub async fn logos_without_tone(&self, after: Option<Uuid>, limit: u32) -> Result<Vec<Toneless>, CatalogError> {
        let limit = i64::from(limit);
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", work_id AS "work?: Uuid", blob AS "blob!" FROM artwork
               WHERE kind = 'logo' AND blob IS NOT NULL AND tone IS NULL AND (?1 IS NULL OR id > ?1)
               ORDER BY id LIMIT ?2"#,
            after,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| Some(Toneless { id: r.id, work: r.work, hash: hash_of(&r.blob)?.to_owned() }))
            .collect())
    }

    /// The logo `logo` has the tone `tone` (`light` or `dark`). `false`,
    /// writing nothing, when it changed since it was read. A provider's
    /// logos are ranked again by it, and their best takes over if it's
    /// fetched; the work is read again.
    pub async fn logo_toned(&self, logo: &Toneless, tone: &str) -> Result<bool, CatalogError> {
        let blob = blob_of(&logo.hash);
        let mut tx = self.db.write().await?;
        let Some(work) = sqlx::query_scalar!(
            r#"UPDATE artwork SET tone = ?3 WHERE id = ?1 AND blob = ?2 AND tone IS NULL
               RETURNING work_id AS "work?: Uuid""#,
            logo.id,
            blob,
            tone
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(false);
        };
        if let Some(work) = work {
            crate::matched::rank_logos(&mut tx, work, self.context.now_ms()).await?;
            take_over(&mut tx, work, "logo").await?;
            drop_unlisted(&mut tx, work).await?;
            let seq = next_seq(&mut tx).await?;
            sqlx::query!("UPDATE works SET seq = ?2 WHERE id = ?1", work, seq).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    /// `work`'s chosen picture of `kind`, if it's been fetched.
    pub async fn chosen_picture(&self, work: Uuid, kind: &str) -> Result<Option<Picture>, CatalogError> {
        Ok(self.chosen_pictures(&[work], kind).await?.remove(&work))
    }

    /// The blob `hash` isn't in the blob store, or isn't whole (the data
    /// folder restored without it, ops.md#restoring): every picture that
    /// refers to it and has an address is fetched again, one beside a
    /// file is read again at its location's next scan (its walk made due),
    /// the provider's chosen meanwhile.
    pub async fn blob_missing(&self, hash: &str) -> Result<BlobMissing, CatalogError> {
        let blob = blob_of(hash);
        let mut tx = self.db.write().await?;
        let refetched = sqlx::query!(
            r#"UPDATE artwork SET blob = NULL, width = NULL, height = NULL, fetch_tries = 0, fetch_retry_at = NULL,
                   fetch_error = NULL
               WHERE blob = ?1 AND url IS NOT NULL
               RETURNING work_id AS "work?: Uuid", box_set_id AS "box_set?: Uuid""#,
            blob
        )
        .fetch_all(&mut *tx)
        .await?;
        // A box set's own are fetched again too; its listings follow.
        let works: Vec<Uuid> = refetched.iter().filter_map(|r| r.work).collect();
        let mut box_sets: Vec<Uuid> = refetched.iter().filter_map(|r| r.box_set).collect();
        // An owner's choice of a picture with no address to fetch it from
        // again (a local one) goes: the work's picture is chosen again.
        let dropped = sqlx::query!(
            r#"DELETE FROM artwork WHERE blob = ?1 AND source = 'owner' AND url IS NULL
               RETURNING work_id AS "work?: Uuid", box_set_id AS "box_set?: Uuid""#,
            blob
        )
        .fetch_all(&mut *tx)
        .await?;
        let owned: Vec<Uuid> = dropped.iter().filter_map(|r| r.work).collect();
        box_sets.extend(dropped.iter().filter_map(|r| r.box_set));
        box_sets.sort_unstable();
        box_sets.dedup();
        // A box set whose chosen poster went has its own back.
        sqlx::query!(
            "UPDATE artwork SET chosen = 1
             WHERE box_set_id IS NOT NULL AND source = 'provider'
               AND id = (SELECT x.id FROM artwork x WHERE x.box_set_id = artwork.box_set_id AND x.kind = artwork.kind
                         AND x.source = 'provider' ORDER BY x.rank, x.id LIMIT 1)
               AND NOT EXISTS (SELECT 1 FROM artwork y WHERE y.box_set_id = artwork.box_set_id
                               AND y.kind = artwork.kind AND y.chosen = 1)"
        )
        .execute(&mut *tx)
        .await?;
        for work in &owned {
            crate::local::local_artwork(&mut tx, &self.context, *work).await?;
        }
        let mut works = works;
        works.extend(owned);
        let local = crate::local::picture_missing(&mut tx, &self.context, hash).await?;
        // People's photos too: fetched again by the same job.
        let people = sqlx::query!(
            "UPDATE people SET photo = NULL, photo_tries = 0, photo_retry_at = NULL
             WHERE photo = ?1 AND photo_url IS NOT NULL",
            blob
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let people = usize::try_from(people).unwrap_or(usize::MAX);
        works.extend(local.works);
        works.sort_unstable();
        works.dedup();
        // A collection's own picture (uploaded, from a link, or Plex's),
        // gone: its automatic shows again, as there's nowhere to fetch it
        // from.
        let named = sqlx::query_scalar!(
            r#"SELECT count(*) AS "n!: i64" FROM collections
               WHERE json_extract(poster_choice, '$.blob') = ?1 OR json_extract(backdrop_choice, '$.blob') = ?1
                  OR json_extract(plex_poster, '$.blob') = ?1 OR json_extract(plex_backdrop, '$.blob') = ?1"#,
            blob
        )
        .fetch_one(&mut *tx)
        .await?;
        // Nothing to fetch: not counted among what's fetched again.
        if named > 0 {
            let seq = next_seq(&mut tx).await?;
            sqlx::query!(
                r#"UPDATE collections SET
                   poster_choice = CASE WHEN json_extract(poster_choice, '$.blob') = ?1
                                        THEN NULL ELSE poster_choice END,
                   backdrop_choice = CASE WHEN json_extract(backdrop_choice, '$.blob') = ?1
                                          THEN NULL ELSE backdrop_choice END,
                   plex_poster = CASE WHEN json_extract(plex_poster, '$.blob') = ?1 THEN NULL ELSE plex_poster END,
                   plex_backdrop = CASE WHEN json_extract(plex_backdrop, '$.blob') = ?1
                                        THEN NULL ELSE plex_backdrop END,
                   seq = ?2
               WHERE json_extract(poster_choice, '$.blob') = ?1 OR json_extract(backdrop_choice, '$.blob') = ?1
                  OR json_extract(plex_poster, '$.blob') = ?1 OR json_extract(plex_backdrop, '$.blob') = ?1"#,
                blob,
                seq
            )
            .execute(&mut *tx)
            .await?;
        }
        // Its locations' walks are due: their scans are queued by the next
        // walks' round should queuing them now fail.
        let due = crate::ids_json(&local.locations);
        sqlx::query!("UPDATE locations SET walked_at = NULL WHERE id IN (SELECT unhex(value) FROM json_each(?1))", due)
            .execute(&mut *tx)
            .await?;
        let missing = BlobMissing { works: works.len() + box_sets.len() + people, to_scan: local.locations };
        if works.is_empty() && box_sets.is_empty() {
            tx.commit().await?;
            return Ok(missing);
        }
        // Their listings show no picture until it's fetched again.
        let seq = next_seq(&mut tx).await?;
        for work in &works {
            sqlx::query!("UPDATE works SET seq = ?2 WHERE id = ?1", work, seq).execute(&mut *tx).await?;
        }
        for set in &box_sets {
            sqlx::query!("UPDATE box_sets SET seq = ?2 WHERE id = ?1", set, seq).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(missing)
    }
}

/// What [`Catalog::blob_missing`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlobMissing {
    /// Works whose pictures changed (an address to fetch again, or a
    /// provider's chosen in a local one's place, which may need fetching),
    /// box sets whose own did, and people whose photos are to be fetched
    /// again.
    pub works: usize,
    /// Locations with a picture beside a file stored as the blob, to scan.
    pub to_scan: Vec<Uuid>,
}

/// `text` cut to at most `bytes`, on a character's boundary.
fn cut(text: &str, bytes: usize) -> &str {
    if text.len() <= bytes {
        return text;
    }
    let mut end = bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The provider's best of `work`'s `kind` takes over from another of its
/// pictures, once it's fetched (catalog.md#artwork); an owner's, local or
/// the file's own choice stays.
async fn take_over(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    work: Uuid,
    kind: &str,
) -> Result<(), CatalogError> {
    sqlx::query!(
        "WITH best AS (SELECT id, blob FROM artwork WHERE work_id = ?1 AND kind = ?2 AND source = 'provider'
                       ORDER BY rank, id LIMIT 1)
         UPDATE artwork SET chosen = (id = (SELECT id FROM best))
         WHERE work_id = ?1 AND kind = ?2 AND source = 'provider'
           AND (SELECT blob FROM best) IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM artwork WHERE work_id = ?1 AND kind = ?2 AND chosen = 1
                           AND source != 'provider')",
        work,
        kind
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Drops `work`'s pictures the provider no longer lists that aren't shown
/// any more.
pub(crate) async fn drop_unlisted(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    work: Uuid,
) -> Result<(), CatalogError> {
    sqlx::query!(
        "DELETE FROM artwork WHERE work_id = ?1 AND source = 'provider' AND rank = ?2 AND chosen = 0",
        work,
        UNLISTED
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// LIKE patterns, as a JSON array, for addresses on the servers `hosts`
/// names (as a parsed address's host is written): the host after the
/// scheme, then a port, a path, a query or nothing. `%`, `_` and `\` in a
/// host are taken as themselves.
pub(crate) fn host_patterns(hosts: &[String]) -> String {
    let patterns = hosts.iter().flat_map(|host| {
        let host = host.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        ["http", "https"].into_iter().flat_map(move |scheme| {
            let at = format!("{scheme}://{host}");
            [at.clone(), format!("{at}:%"), format!("{at}/%"), format!("{at}?%"), format!("{at}#%")]
        })
    });
    Value::Array(patterns.map(Value::String).collect()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_double_up_to_a_day() {
        assert_eq!(fetch_again_after(1), FETCH_AGAIN_FIRST);
        assert_eq!(fetch_again_after(2), FETCH_AGAIN_FIRST * 2);
        assert!(fetch_again_after(9) < FETCH_AGAIN_AT_MOST);
        assert_eq!(fetch_again_after(10), FETCH_AGAIN_AT_MOST);
        assert_eq!(fetch_again_after(u32::MAX), FETCH_AGAIN_AT_MOST);
    }

    #[test]
    fn reasons_are_cut_between_characters() {
        assert_eq!(cut("abc", 5), "abc");
        assert_eq!(cut("aé", 2), "a");
        assert_eq!(cut("aé", 3), "aé");
    }
}
