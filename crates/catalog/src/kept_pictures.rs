//! Which pictures in the blob store something still names, and how long one
//! nothing names is kept (catalog.md#artwork).
//!
//! The one place that knows everything that can name a picture is
//! [`named`]: whatever removes a picture asks it first. A column that starts
//! naming pictures joins one of its two queries; a test goes through the
//! whole schema and fails for a column named as a picture's that it doesn't
//! know.
//!
//! - **A picture something let go of** (a cover forgotten, an old poster of
//!   a title that isn't here) goes at once, unless something else names it
//!   or it's waiting ([`unkept`]).
//! - **Any other** is found by the daily clear-up
//!   (`metadata::clear_up`): it goes once every look for
//!   [`PICTURES_WAIT_MS`] has found nothing naming it, asked once more in
//!   the transaction that lets it go. So one just stored and about to be
//!   named, one an administrator added and hasn't chosen yet, and one a
//!   backup under way still lists are all left.

use std::collections::HashSet;

use futures_util::TryStreamExt;
use serde_json::Value;

use crate::{Catalog, CatalogError};

/// How long a picture nothing names is kept: from the first look that found
/// it so, and from when an administrator last added it.
pub const PICTURES_WAIT_MS: i64 = 7 * crate::covers::DAY_MS;

/// The hashes in `hashes` that something names. Anything unclear counts: a
/// column that holds more than a hash (JSON) names every hash found in its
/// text, whether or not it can be read as JSON.
async fn named(conn: &mut sqlx::SqliteConnection, hashes: &[String]) -> Result<HashSet<String>, CatalogError> {
    let mut left: HashSet<&str> = hashes.iter().map(String::as_str).collect();
    let mut found = HashSet::new();
    if left.is_empty() {
        return Ok(found);
    }
    // Columns are read both ways a picture is written: `blob:<hash>`, and
    // the hash alone.
    let asked = left.iter().flat_map(|h| [Value::String((*h).to_owned()), Value::String(format!("blob:{h}"))]);
    let asked = Value::Array(asked.collect()).to_string();
    let exact = sqlx::query_scalar!(
        r#"WITH asked AS MATERIALIZED (SELECT value FROM json_each(?1))
           SELECT blob AS "name!: String" FROM artwork WHERE blob IN (SELECT value FROM asked)
           UNION SELECT photo FROM people WHERE photo IN (SELECT value FROM asked)
           UNION SELECT logo_hash FROM live_channels WHERE logo_hash IN (SELECT value FROM asked)
           UNION SELECT blob FROM candidate_posters WHERE blob IN (SELECT value FROM asked)
           UNION SELECT poster FROM titles_not_here WHERE poster IN (SELECT value FROM asked)
           UNION SELECT blob FROM composed_covers WHERE blob IN (SELECT value FROM asked)"#,
        asked
    )
    .fetch_all(&mut *conn)
    .await?;
    for name in &exact {
        let hash = crate::artwork::hash_of(name).unwrap_or(name);
        if left.remove(hash) {
            found.insert(hash.to_owned());
        }
    }
    if left.is_empty() {
        return Ok(found);
    }
    // Text with pictures in it: the posters a cover is made from, a
    // collection's choices and what Plex brought, the pictures beside files
    // as they were last read, and what a move from Plex brought.
    let mut texts = sqlx::query_scalar!(
        r#"SELECT posters AS "text!: String" FROM composed_covers
           UNION ALL SELECT c.value FROM collections k,
               json_each(json_array(k.poster, k.backdrop, k.icon, k.poster_background, k.poster_choice,
                                    k.backdrop_choice, k.plex_poster, k.plex_backdrop)) c
               WHERE c.value IS NOT NULL
           UNION ALL SELECT poster FROM playlists WHERE poster IS NOT NULL
           UNION ALL SELECT sidecars FROM files WHERE length(sidecars) >= 64
           UNION ALL SELECT value FROM moving_in_brought WHERE length(value) >= 64"#
    )
    .fetch(&mut *conn);
    while let Some(text) = texts.try_next().await? {
        for hash in hashes_in(&text) {
            if left.remove(hash) {
                found.insert(hash.to_owned());
            }
        }
        if left.is_empty() {
            break;
        }
    }
    Ok(found)
}

/// Every run of 64 characters of hex in `text`: what a hash looks like,
/// wherever it is.
fn hashes_in(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_hexdigit()).filter(|run| run.len() == 64)
}

/// Those of `gone` the blob store may drop, each once: nothing names them,
/// and they aren't waiting (added to choose from, or left to the clear-up).
pub(crate) async fn unkept(
    conn: &mut sqlx::SqliteConnection,
    mut gone: Vec<String>,
) -> Result<Vec<String>, CatalogError> {
    gone.sort_unstable();
    gone.dedup();
    if gone.is_empty() {
        return Ok(gone);
    }
    let mut kept = named(&mut *conn, &gone).await?;
    let asked = Value::Array(gone.iter().cloned().map(Value::String).collect()).to_string();
    kept.extend(
        sqlx::query_scalar!("SELECT hash FROM pictures_waiting WHERE hash IN (SELECT value FROM json_each(?1))", asked)
            .fetch_all(&mut *conn)
            .await?,
    );
    gone.retain(|hash| !kept.contains(hash));
    Ok(gone)
}

impl Catalog {
    /// Notes that an administrator added the picture `hash` to choose from,
    /// or is choosing it now: it's kept for [`PICTURES_WAIT_MS`] from now,
    /// named or not.
    pub async fn picture_added(&self, hash: &str) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO pictures_waiting (hash, added) VALUES (?1, ?2)
             ON CONFLICT (hash) DO UPDATE SET added = excluded.added",
            hash,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// One look at some of the blob store's pictures: those nothing names
    /// are noted, with since when, and those something names again aren't
    /// any more.
    pub async fn look_at_pictures(&self, hashes: &[String]) -> Result<(), CatalogError> {
        let named = {
            let mut conn = self.db.read().acquire().await?;
            named(&mut conn, hashes).await?
        };
        let now = self.context.now_ms();
        let (named, unnamed): (Vec<&String>, Vec<&String>) = hashes.iter().partition(|h| named.contains(*h));
        let json = |hashes: Vec<&String>| {
            Value::Array(hashes.into_iter().map(|h| Value::String(h.clone())).collect()).to_string()
        };
        let (named, unnamed) = (json(named), json(unnamed));
        // Read first: most looks change nothing, and never take the writer.
        let changes = sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64"
               WHERE EXISTS (SELECT 1 FROM pictures_waiting WHERE unnamed IS NOT NULL
                             AND hash IN (SELECT value FROM json_each(?1)))
                  OR EXISTS (SELECT 1 FROM json_each(?2) a WHERE NOT EXISTS
                                 (SELECT 1 FROM pictures_waiting w WHERE w.hash = a.value AND w.unnamed <= ?3))"#,
            named,
            unnamed,
            now
        )
        .fetch_optional(self.db.read())
        .await?;
        if changes.is_none() {
            return Ok(());
        }
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "UPDATE pictures_waiting SET unnamed = NULL
             WHERE unnamed IS NOT NULL AND hash IN (SELECT value FROM json_each(?1))",
            named
        )
        .execute(&mut *tx)
        .await?;
        // One noted later than now was noted by a clock set wrong.
        sqlx::query!(
            "INSERT INTO pictures_waiting (hash, unnamed) SELECT value, ?2 FROM json_each(?1) WHERE true
             ON CONFLICT (hash) DO UPDATE SET unnamed = excluded.unnamed
             WHERE unnamed IS NULL OR unnamed > excluded.unnamed",
            unnamed,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// After a whole look at the store, the pictures to drop from it:
    /// waiting for [`PICTURES_WAIT_MS`], and named by nothing now either.
    /// They're no longer noted, so one still in the store at the next look
    /// (just stored again) waits as long again.
    pub async fn pictures_let_go(&self) -> Result<Vec<String>, CatalogError> {
        let before = self.context.now_ms() - PICTURES_WAIT_MS;
        let mut tx = self.db.write().await?;
        // Added long enough ago, and chosen since, or gone from the store.
        sqlx::query!("DELETE FROM pictures_waiting WHERE unnamed IS NULL AND (added IS NULL OR added <= ?1)", before)
            .execute(&mut *tx)
            .await?;
        let due = sqlx::query_scalar!(
            "SELECT hash FROM pictures_waiting WHERE unnamed <= ?1 AND (added IS NULL OR added <= ?1)",
            before
        )
        .fetch_all(&mut *tx)
        .await?;
        if due.is_empty() {
            tx.commit().await?;
            return Ok(due);
        }
        let named = named(&mut tx, &due).await?;
        sqlx::query!("DELETE FROM pictures_waiting WHERE unnamed <= ?1 AND (added IS NULL OR added <= ?1)", before)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(due.into_iter().filter(|hash| !named.contains(hash)).collect())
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
