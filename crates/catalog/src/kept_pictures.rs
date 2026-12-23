//! Which of the blob store's pictures the catalog still uses, and how long
//! one nothing uses is kept (catalog.md#artwork).
//!
//! The one place that knows everything that can name a picture is
//! [`unnamed`]: a column that starts naming pictures joins its query, and a
//! test goes through the whole schema and fails for a column named as a
//! picture's that isn't there.
//!
//! Nothing drops a picture as it stops using it. The daily clear-up
//! (`metadata::clear_up`) finds it instead: it goes once every look for
//! [`PICTURES_WAIT_MS`] has found nothing naming it, asked once more just
//! before it goes. So one just stored and about to be named, one an administrator
//! added and hasn't chosen yet, and one a backup under way still lists are
//! all left.

use std::collections::HashSet;

use futures_util::TryStreamExt;
use serde_json::Value;

use crate::{Catalog, CatalogError};

/// How long a picture nothing names is kept: from the first look that found
/// it so, and from when an administrator last added it.
pub const PICTURES_WAIT_MS: i64 = 7 * crate::covers::DAY_MS;

/// The most pictures asked about and let go at once
/// ([`Catalog::pictures_due`]): few enough to be removed well within the
/// time the blob store keeps one stored or held just now.
const LET_GO_AT_ONCE: i64 = 500;

/// Those of `hashes` that nothing names. Everything that can name a picture
/// is read once, as text, and every hash found in it counts, whether it's
/// `blob:<hash>`, the hash alone or in JSON, and whether or not that JSON
/// can be read.
async fn unnamed(db: &db::Db, mut hashes: HashSet<String>) -> Result<HashSet<String>, CatalogError> {
    let mut texts = sqlx::query_scalar!(
        r#"SELECT blob AS "text!: String" FROM artwork WHERE blob IS NOT NULL
           UNION ALL SELECT photo FROM people WHERE photo IS NOT NULL
           UNION ALL SELECT logo_hash FROM live_channels WHERE logo_hash IS NOT NULL
           UNION ALL SELECT blob FROM candidate_posters WHERE blob IS NOT NULL
           UNION ALL SELECT poster FROM titles_not_here WHERE poster IS NOT NULL
           UNION ALL SELECT blob FROM composed_covers WHERE blob IS NOT NULL
           UNION ALL SELECT posters FROM composed_covers
           UNION ALL SELECT c.value FROM collections k,
               json_each(json_array(k.poster, k.backdrop, k.icon, k.poster_background, k.poster_choice,
                                    k.backdrop_choice, k.plex_poster, k.plex_backdrop)) c
               WHERE c.value IS NOT NULL
           UNION ALL SELECT poster FROM playlists WHERE poster IS NOT NULL
           UNION ALL SELECT sidecars FROM files WHERE length(sidecars) >= 64
           UNION ALL SELECT value FROM moving_in_brought WHERE length(value) >= 64"#
    )
    .fetch(db.read());
    while !hashes.is_empty()
        && let Some(text) = texts.try_next().await?
    {
        for hash in hashes_in(&text) {
            hashes.remove(hash);
        }
    }
    Ok(hashes)
}

/// Every run of 64 characters of hex in `text`: what a hash looks like,
/// wherever it is.
fn hashes_in(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_hexdigit()).filter(|run| run.len() == 64)
}

impl Catalog {
    /// Notes that an administrator added the picture `hash` to choose from,
    /// or is choosing it now: it's kept for [`PICTURES_WAIT_MS`] from now,
    /// named or not. One added later than now keeps that: the clock may be
    /// behind.
    pub async fn picture_added(&self, hash: &str) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO pictures_waiting (hash, added) VALUES (?1, ?2)
             ON CONFLICT (hash) DO UPDATE SET added = max(ifnull(added, 0), excluded.added)",
            hash,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// One look at every picture in the blob store (`stored`): those nothing
    /// names are noted, with since when, and the others aren't any more.
    pub async fn look_at_pictures(&self, stored: HashSet<String>) -> Result<(), CatalogError> {
        let unnamed = unnamed(&self.db, stored).await?;
        let unnamed = Value::from(unnamed.into_iter().collect::<Vec<_>>()).to_string();
        let now = self.context.now_ms();
        let before = now - PICTURES_WAIT_MS;
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "UPDATE pictures_waiting SET unnamed = NULL
             WHERE unnamed IS NOT NULL AND hash NOT IN (SELECT value FROM json_each(?1))",
            unnamed
        )
        .execute(&mut *tx)
        .await?;
        // One noted later than now was noted by a clock set wrong. When one was
        // added is left as it is: the clock may be what's wrong now, and
        // keeping it too long is the safe way to be mistaken.
        sqlx::query!(
            "INSERT INTO pictures_waiting (hash, unnamed) SELECT value, ?2 FROM json_each(?1) WHERE true
             ON CONFLICT (hash) DO UPDATE SET unnamed = excluded.unnamed
             WHERE unnamed IS NULL OR unnamed > excluded.unnamed",
            unnamed,
            now
        )
        .execute(&mut *tx)
        .await?;
        // Added long enough ago, and chosen since, or gone from the store.
        sqlx::query!("DELETE FROM pictures_waiting WHERE unnamed IS NULL AND (added IS NULL OR added <= ?1)", before)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// After a look, the next pictures to drop from the blob store: at most
    /// [`LET_GO_AT_ONCE`] of those that have waited for [`PICTURES_WAIT_MS`]
    /// and that nothing names now either. `None` once none are left. Those
    /// something names after all wait no more, so a batch can be empty with
    /// more to come. Say when they're dropped ([`Self::pictures_gone`])
    /// before asking for the next.
    ///
    /// One named from here on is safe too: what names a picture stores it or
    /// holds it first, and the blob store keeps one stored or held just now.
    pub async fn pictures_due(&self) -> Result<Option<HashSet<String>>, CatalogError> {
        let before = self.context.now_ms() - PICTURES_WAIT_MS;
        let due = sqlx::query_scalar!(
            r#"SELECT hash AS "hash!: String" FROM pictures_waiting
               WHERE unnamed <= ?1 AND (added IS NULL OR added <= ?1) LIMIT ?2"#,
            before,
            LET_GO_AT_ONCE
        )
        .fetch_all(self.db.read())
        .await?;
        if due.is_empty() {
            return Ok(None);
        }
        let unnamed = unnamed(&self.db, due.iter().cloned().collect()).await?;
        let named: Vec<&String> = due.iter().filter(|hash| !unnamed.contains(*hash)).collect();
        if !named.is_empty() {
            self.no_longer_waiting(&named, before).await?;
        }
        Ok(Some(unnamed))
    }

    /// `hashes`, from [`Self::pictures_due`], were dropped from the blob
    /// store. They're no longer noted, so one it kept waits as long again
    /// from the next look.
    pub async fn pictures_gone(&self, hashes: &HashSet<String>) -> Result<(), CatalogError> {
        let before = self.context.now_ms() - PICTURES_WAIT_MS;
        self.no_longer_waiting(&hashes.iter().collect::<Vec<_>>(), before).await
    }

    /// Drops the notes of `hashes`, but for one added since `before`.
    async fn no_longer_waiting(&self, hashes: &[&String], before: i64) -> Result<(), CatalogError> {
        let hashes = Value::from(hashes.iter().map(|hash| hash.as_str()).collect::<Vec<_>>()).to_string();
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "DELETE FROM pictures_waiting
             WHERE hash IN (SELECT value FROM json_each(?1)) AND (added IS NULL OR added <= ?2)",
            hashes,
            before
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_is_found_wherever_it_is_in_a_text() {
        let (a, b) = ("a1".repeat(32), "0f".repeat(32));
        let text = format!(r#"[{{"hash":"{a}","n":1}},"blob:{b}"  cut sho"#);
        assert_eq!(hashes_in(&text).collect::<Vec<_>>(), [a.as_str(), b.as_str()]);
        assert_eq!(hashes_in(&a).collect::<Vec<_>>(), [a.as_str()]);
        assert_eq!(hashes_in(&a[1..]).count(), 0);
        assert_eq!(hashes_in(&format!("{a}0")).count(), 0);
    }
}
