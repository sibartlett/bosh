//! Programs matched to works (live.md#the-guide): a program with a series
//! and episode numbers, a title, an air date, or a movie's title and year,
//! is matched to its episode or movie among the catalog's works, by the
//! catalog's own finding ([`catalog::Catalog::find_work`]). Matched
//! programs show their work's artwork and summary, and recordings of them
//! land on it. A program matched to nothing gets a work of its own, with
//! the guide's metadata, when a rule first wants it (recordings).

use std::collections::HashMap;

use uuid::Uuid;

use crate::recordings::programs::AiringRow;
use crate::{Live, LiveError};

/// Programs read and written at once.
const BATCH: i64 = 1_000;

impl Live {
    /// Matches the programs of `guide` (every guide's, for `None`) not yet
    /// matched, and tries again those that matched nothing before. Returns
    /// how many were matched.
    pub async fn match_programs(&self, guide: Option<Uuid>) -> Result<usize, LiveError> {
        let Some(catalog) = self.0.catalog.get().cloned() else { return Ok(0) };
        let zone = self.0.context.zone();
        let mut tx = self.0.db.write().await?;
        sqlx::query!(
            "UPDATE live_programs SET matched = 0 WHERE work_id IS NULL AND matched = 1 AND (?1 IS NULL OR guide = ?1)",
            guide
        )
        .execute(&mut *tx)
        .await?;
        // A work merged or pruned since: matched again.
        sqlx::query!(
            "UPDATE live_programs SET work_id = NULL, matched = 0
             WHERE work_id IS NOT NULL AND (?1 IS NULL OR guide = ?1)
               AND NOT EXISTS (SELECT 1 FROM works w WHERE w.id = live_programs.work_id)",
            guide
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        // One finding a program, however many airings it has.
        let mut found: HashMap<String, Option<Uuid>> = HashMap::new();
        let mut matched = 0;
        loop {
            let rows = sqlx::query!(
                r#"SELECT guide AS "guide: Uuid", channel, start, stop, title, subtitle, categories, season, episode,
                          year, series_id, episode_id, original_air_date
                   FROM live_programs WHERE matched = 0 AND (?1 IS NULL OR guide = ?1) LIMIT ?2"#,
                guide,
                BATCH
            )
            .fetch_all(self.0.db.read())
            .await?;
            if rows.is_empty() {
                break;
            }
            let mut results: Vec<(Uuid, String, i64, Option<Uuid>)> = Vec::with_capacity(rows.len());
            for r in rows {
                let airing = AiringRow {
                    channel: Uuid::nil(),
                    channel_name: String::new(),
                    group: None,
                    start: r.start,
                    stop: r.stop,
                    title: r.title,
                    subtitle: r.subtitle,
                    description: None,
                    categories: serde_json::from_str(&r.categories).unwrap_or_default(),
                    season: r.season,
                    episode: r.episode,
                    year: r.year,
                    series_id: r.series_id,
                    episode_id: r.episode_id,
                    original_air_date: r.original_air_date,
                    new: false,
                    work: None,
                };
                let key = airing.program_key();
                let work = match found.get(&key) {
                    Some(work) => *work,
                    None => {
                        let work = catalog.find_work(&airing.guess(&zone)).await?;
                        found.insert(key, work);
                        work
                    }
                };
                if work.is_some() {
                    matched += 1;
                }
                results.push((r.guide, r.channel, r.start, work));
            }
            let mut tx = self.0.db.write().await?;
            for (guide, channel, start, work) in results {
                sqlx::query!(
                    "UPDATE live_programs SET work_id = ?4, matched = 1 WHERE guide = ?1 AND channel = ?2 AND start = ?3",
                    guide,
                    channel,
                    start,
                    work
                )
                .execute(&mut *tx)
                .await?;
            }
            tx.commit().await?;
        }
        Ok(matched)
    }
}
