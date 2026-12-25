//! Guides (live.md#the-guide): each guide connection's channels and, for
//! those the lineup's feeds point to, their programs for the days kept
//! ahead, refreshed as a Live job; then each channel's guide chosen again.

use std::collections::{HashMap, HashSet};

use futures_util::StreamExt;
use live_api::{GuideChannelId, GuideError, Program, guide_source_of, match_channel};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::names::{loose_id, match_key, tagged_key};
use crate::{Live, LiveError};

/// Programs before now kept, for what's on.
const KEPT_BEHIND: i64 = 6 * 3_600_000;
/// The most programs a channel keeps a day.
const PROGRAMS_A_DAY: usize = 200;
/// Programs written in one transaction, so a large guide never holds the
/// database's writer for long.
const PROGRAMS_A_WRITE: usize = 2_000;
/// How long before a program the guide had a new one that overlaps it may
/// start, after a read that failed part way: longer ones are rare, and a
/// whole read tidies them.
const OVERLAP_LOOKED_BACK: i64 = 12 * 3_600_000;

/// A guide, as administrators see it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GuideView {
    /// Its connection's id.
    pub id: Uuid,
    pub name: String,
    /// `xmltv`, `xtream`, `hdhomerun`, `schedules_direct`.
    pub integration: String,
    pub position: i64,
    pub refreshed: Option<i64>,
    /// Why its last refresh failed, or what it found amiss (an empty
    /// lineup, kept as it was): a key the client words.
    pub refresh_error: Option<String>,
    pub channels: i64,
    /// The lineup's channels that take their programs from it.
    pub used_by: i64,
    /// A channel that's shown has a program to come from it, which is what
    /// a recording rule brought from elsewhere is made from.
    pub coming_up: bool,
}

impl Live {
    /// The guides, in order.
    pub async fn guides(&self) -> Result<Vec<GuideView>, LiveError> {
        let now = self.now();
        let rows = sqlx::query!(
            r#"SELECT g.connection_id AS "id: Uuid", g.position, g.refreshed, g.refresh_error,
                      (SELECT COUNT(*) FROM live_guide_channels c WHERE c.guide = g.connection_id) AS "channels!: i64",
                      (SELECT COUNT(*) FROM live_channels c WHERE c.guide = g.connection_id) AS "used_by!: i64",
                      EXISTS (SELECT 1 FROM live_channels c
                              JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
                              WHERE c.guide = g.connection_id AND c.shown = 1 AND p.stop > ?1) AS "coming_up!: bool"
               FROM live_guides g ORDER BY g.position"#,
            now
        )
        .fetch_all(self.0.db.read())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(info) = self.0.connections.store().get(row.id).await? else { continue };
            out.push(GuideView {
                id: row.id,
                name: info.name,
                integration: info.integration,
                position: row.position,
                refreshed: row.refreshed,
                refresh_error: row.refresh_error,
                channels: row.channels,
                used_by: row.used_by,
                coming_up: row.coming_up,
            });
        }
        Ok(out)
    }

    /// Reads `guide` again: its channels, and the programs of those the
    /// lineup points to, for the days kept ahead.
    pub async fn refresh_guide(&self, guide: Uuid) -> Result<usize, LiveError> {
        match self.refresh_guide_inner(guide).await {
            Ok(done) => Ok(done),
            Err(err) => {
                let key = match &err {
                    LiveError::Provider(key) => key.clone(),
                    _ => "live.refresh_failed".to_owned(),
                };
                // Counted, so the next is tried later each time.
                let now = self.now();
                let mut tx = self.0.db.write().await?;
                sqlx::query!(
                    "UPDATE live_guides SET refresh_error = ?2, failures = failures + 1, failed = ?3
                     WHERE connection_id = ?1",
                    guide,
                    key,
                    now
                )
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                Err(err)
            }
        }
    }

    async fn refresh_guide_inner(&self, id: Uuid) -> Result<usize, LiveError> {
        let connection = self.0.connections.get(id).ok_or_else(|| LiveError::Provider("live.not_open".into()))?;
        let source = guide_source_of(connection.as_ref())
            .ok_or_else(|| LiveError::Provider("live.not_a_guide_source".into()))?;
        let channels = source.guide_channels().await.map_err(|err| LiveError::Provider(guide_reason(&err)))?;

        // The guide's channels the lineup's feeds point to, by id or name:
        // feeds of providers chosen from, in groups shown or on channels
        // shown, not every feed of a lineup of thousands.
        let feeds = sqlx::query!(
            r#"SELECT DISTINCT f.guide_id, f.name, f.number, p.tuner FROM live_feeds f
             JOIN live_providers p ON p.connection_id = f.provider AND p.choosing = 0
             LEFT JOIN live_group_sources s ON s.provider = f.provider AND s.source_name = f.source_group
             LEFT JOIN live_groups g ON g.id = s.group_id
             WHERE f.divider = 0 AND f.missing_since IS NULL
               AND ((COALESCE(g.hidden, 0) = 0 AND COALESCE(s.left_out, 0) = 0) OR f.channel_id IN (SELECT id FROM live_channels WHERE shown = 1))"#
        )
        .fetch_all(self.0.db.read())
        .await?;
        let ids: HashSet<String> = feeds.iter().filter_map(|f| f.guide_id.as_deref().map(loose_id)).collect();
        // A feed's name, and with its bracketed words: `BBC One (Scotland)`
        // finds `BBC One Scotland` before `BBC One`.
        let names: HashSet<String> = feeds.iter().flat_map(|f| [match_key(&f.name), tagged_key(&f.name)]).collect();
        // A tuner's channels, matched to the guide's stations by number,
        // then call sign (Schedules Direct's, a tuner's own guide).
        let mut stations: HashSet<String> = HashSet::new();
        for feed in feeds.iter().filter(|f| f.tuner != 0) {
            if let Some((station, _)) = match_channel(&channels, feed.number.as_deref(), &feed.name) {
                stations.insert(station.id.0.clone());
            }
        }
        drop(feeds);
        let chosen: HashSet<String> = sqlx::query_scalar!(
            r#"SELECT set_guide_channel AS "c!" FROM live_channels WHERE set_guide = ?1 AND set_guide_channel IS NOT NULL"#,
            id
        )
        .fetch_all(self.0.db.read())
        .await?
        .into_iter()
        .collect();
        let wanted: Vec<GuideChannelId> = channels
            .iter()
            .filter(|c| {
                chosen.contains(&c.id.0)
                    || stations.contains(&c.id.0)
                    || ids.contains(&loose_id(&c.id.0))
                    || names.contains(&match_key(&c.name))
                    // `BBC One (Scotland)` for a feed named `BBC One Scotland`.
                    || names.contains(&tagged_key(&c.name))
                    || c.other_names.iter().any(|n| names.contains(&match_key(n)))
            })
            .map(|c| c.id.clone())
            .collect();

        let mut tx = self.0.db.write().await?;
        sqlx::query!("DELETE FROM live_guide_channels WHERE guide = ?1", id).execute(&mut *tx).await?;
        for channel in &channels {
            let key = match_key(&channel.name);
            let numbers = serde_json::to_string(&channel.numbers).unwrap_or_else(|_| "[]".into());
            let other_keys =
                serde_json::to_string(&other_keys(&key, &channel.other_names)).unwrap_or_else(|_| "[]".into());
            sqlx::query!(
                "INSERT INTO live_guide_channels (guide, channel, name, match_key, call_sign, numbers, affiliate,
                                                  other_keys)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (guide, channel) DO NOTHING",
                id,
                channel.id.0,
                channel.name,
                key,
                channel.call_sign,
                numbers,
                channel.affiliate,
                other_keys
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        drop(channels);

        let days = i64::from(self.settings().await?.days_ahead);
        let now = self.now();
        let moment = |ms: i64| {
            jiff::Timestamp::from_millisecond(ms).map_err(|_| LiveError::Provider("live.refresh_failed".into()))
        };
        let window = moment(now - KEPT_BEHIND)?..moment(now + days * 86_400_000)?;
        let per_channel = PROGRAMS_A_DAY * usize::try_from(days + 1).unwrap_or(1);
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut batch: Vec<Program> = Vec::with_capacity(PROGRAMS_A_WRITE);
        let mut kept = 0;
        // All of them in one read: a guide service counts each as a request.
        // Written as they come, a batch at a time, each marked with this
        // refresh; those it didn't see go at the end.
        let mut stream = source.programs(&wanted, window);
        let failed = loop {
            let program = match stream.next().await {
                Some(Ok(program)) => program,
                Some(Err(err)) => {
                    tracing::warn!(guide = %id, "a guide's programs can't be read: {err}");
                    break Some(LiveError::Provider(guide_reason(&err)));
                }
                None => break None,
            };
            let count = counts.entry(program.channel.0.clone()).or_default();
            if *count < per_channel {
                *count += 1;
                batch.push(program);
            }
            if batch.len() >= PROGRAMS_A_WRITE {
                kept += self.write_programs(id, now, &mut batch).await?;
            }
        };
        drop(stream);
        // Those read whole before a failure are written too: the reader
        // gives only programmes that ended.
        kept += self.write_programs(id, now, &mut batch).await?;
        // A read that fails part way (a guide cut off before its end) leaves
        // the programs it had: those it didn't see go only after a whole read.
        if let Some(err) = failed {
            self.after_part_read(id, now, now - KEPT_BEHIND).await;
            // Its channels were written whole, and programs with them: the
            // lineup's are matched to them again, as after a whole read.
            if let Err(err) = self.rebuild().await {
                tracing::warn!(guide = %id, "channels can't be matched to a guide read part way: {err}");
            }
            return Err(err);
        }

        let mut tx = self.0.db.write().await?;
        sqlx::query!("DELETE FROM live_programs WHERE guide = ?1 AND seen != ?2", id, now).execute(&mut *tx).await?;
        sqlx::query!(
            "UPDATE live_guides SET refreshed = ?2, refresh_error = NULL, failures = 0, failed = NULL
             WHERE connection_id = ?1",
            id,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.0.on_air.forget();
        self.rebuild().await?;
        // Its programs matched to works, those not yet matched tried again:
        // the catalog may have them now.
        if let Err(err) = self.match_programs(Some(id)).await {
            tracing::warn!(guide = %id, "a guide's programs can't be matched to works: {err}");
        }
        self.0.guides_read.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(kept)
    }

    /// After a read of a guide that failed part way, with what came before
    /// it written: the programs it had that those overlap go, as do those
    /// over before `kept_from`, so a guide that's always cut off neither
    /// shows two programs at once nor keeps its past for ever. The rest stay
    /// until a whole read. What fails here is logged: the read's failure is
    /// the refresh's.
    async fn after_part_read(&self, id: Uuid, seen: i64, kept_from: i64) {
        let tidied = async {
            let mut tx = self.0.db.write().await?;
            // A new program is looked for from `OVERLAP_LOOKED_BACK` before
            // each the guide had, so each looks at a few hours of its channel.
            sqlx::query!(
                "DELETE FROM live_programs AS o WHERE o.guide = ?1 AND o.seen != ?2
                   AND (o.stop <= ?3 OR EXISTS (SELECT 1 FROM live_programs n
                          WHERE n.guide = ?1 AND n.channel = o.channel
                            AND n.start > o.start - ?4 AND n.start < o.stop
                            AND n.seen = ?2 AND n.stop > o.start))",
                id,
                seen,
                kept_from,
                OVERLAP_LOOKED_BACK
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok::<_, LiveError>(())
        };
        if let Err(err) = tidied.await {
            tracing::warn!(guide = %id, "a guide read part way can't be tidied: {err}");
        }
        self.0.on_air.forget();
        if let Err(err) = self.match_programs(Some(id)).await {
            tracing::warn!(guide = %id, "a guide's programs can't be matched to works: {err}");
        }
    }

    /// Writes a batch of a guide's programs, marked as seen by the refresh
    /// at `seen`; the batch is emptied.
    async fn write_programs(&self, id: Uuid, seen: i64, batch: &mut Vec<Program>) -> Result<usize, LiveError> {
        if batch.is_empty() {
            return Ok(0);
        }
        let mut tx = self.0.db.write().await?;
        // The first of two programs at one start is kept, as the guide
        // lists them.
        let mut written = 0;
        for p in batch.iter() {
            let categories = serde_json::to_string(&p.genres).unwrap_or_else(|_| "[]".into());
            let (new, live) = (i64::from(p.new), i64::from(p.live));
            let (start, stop) = (p.start.as_millisecond(), p.end.as_millisecond());
            let (season, episode, year) = (p.season.map(i64::from), p.episode.map(i64::from), p.year.map(i64::from));
            let air_date = p.original_air_date.map(|d| d.to_string());
            let rating = p.ratings.first().map(|r| r.code.as_str());
            let search_title = catalog::alike(&p.title);
            written += sqlx::query!(
                "INSERT INTO live_programs (guide, channel, start, stop, title, subtitle, description, categories,
                     season, episode, year, series_id, episode_id, original_air_date, new, live, rating, seen,
                     search_title)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
                 ON CONFLICT (guide, channel, start) DO UPDATE SET
                     stop = excluded.stop, title = excluded.title, search_title = excluded.search_title, subtitle = excluded.subtitle,
                     description = excluded.description, categories = excluded.categories,
                     season = excluded.season, episode = excluded.episode, year = excluded.year,
                     series_id = excluded.series_id, episode_id = excluded.episode_id,
                     original_air_date = excluded.original_air_date, new = excluded.new, live = excluded.live,
                     rating = excluded.rating, seen = excluded.seen,
                     -- Another program at that time is matched again.
                     work_id = CASE WHEN live_programs.title = excluded.title AND live_programs.subtitle IS excluded.subtitle
                         AND live_programs.season IS excluded.season AND live_programs.episode IS excluded.episode
                         AND live_programs.year IS excluded.year THEN live_programs.work_id END,
                     matched = CASE WHEN live_programs.title = excluded.title AND live_programs.subtitle IS excluded.subtitle
                         AND live_programs.season IS excluded.season AND live_programs.episode IS excluded.episode
                         AND live_programs.year IS excluded.year THEN live_programs.matched ELSE 0 END
                 WHERE live_programs.seen != excluded.seen",
                id,
                p.channel.0,
                start,
                stop,
                p.title,
                p.episode_title,
                p.description,
                categories,
                season,
                episode,
                year,
                p.series_id,
                p.program_id,
                air_date,
                new,
                live,
                rating,
                seen,
                search_title
            )
            .execute(&mut *tx)
            .await?
            .rows_affected();
        }
        tx.commit().await?;
        self.0.on_air.forget();
        batch.clear();
        Ok(usize::try_from(written).unwrap_or(usize::MAX))
    }

    /// Puts the guides in `order`; those it doesn't name keep theirs, after.
    pub async fn order_guides(&self, order: &[Uuid]) -> Result<(), LiveError> {
        let mut tx = self.0.db.write().await?;
        let known: Vec<Uuid> =
            sqlx::query_scalar!(r#"SELECT connection_id AS "id: Uuid" FROM live_guides ORDER BY position"#)
                .fetch_all(&mut *tx)
                .await?;
        let mut ordered: Vec<Uuid> = Vec::new();
        for id in order.iter().chain(known.iter()) {
            if known.contains(id) && !ordered.contains(id) {
                ordered.push(*id);
            }
        }
        for (position, id) in ordered.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            sqlx::query!("UPDATE live_guides SET position = ?2 WHERE connection_id = ?1", id, position)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.rebuild().await
    }
}

/// A guide channel's other names as match keys: each once, none empty, and
/// not its name's own `key`.
fn other_keys(key: &str, other_names: &[String]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for other in other_names.iter().map(|n| match_key(n)) {
        if !other.is_empty() && other != key && !keys.contains(&other) {
            keys.push(other);
        }
    }
    keys
}

/// Why a guide couldn't be read, as a key the client words: the account's
/// own reason where the guide gives one.
fn guide_reason(err: &GuideError) -> String {
    match err {
        GuideError::Refused(reason) => reason.key.clone(),
        GuideError::RateLimited => "live.limited".into(),
        GuideError::Unavailable(_) => "cant_connect".into(),
        GuideError::Malformed(_) => "live.malformed".into(),
        GuideError::CutOff => "live.guide_cut_off".into(),
        GuideError::NotFound => "live.not_found".into(),
        GuideError::TooLarge => "live.too_large".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_that_is_its_own_guide_says_why_its_guide_failed() {
        let why = |err| guide_reason(&live_api::guide_error(err));
        assert_eq!(why(live_api::LiveError::NotFound), "live.not_found");
        assert_eq!(why(live_api::LiveError::TooLarge), "live.too_large");
        assert_eq!(why(live_api::LiveError::CutOff), "live.guide_cut_off");
        assert_eq!(why(live_api::LiveError::Malformed("a page".into())), "live.malformed");
    }

    #[test]
    fn a_guide_channels_other_names_are_kept_once_as_keys() {
        let others = ["BBC1".to_owned(), "BBC 1".to_owned(), "BBC One HD".to_owned(), "!!".to_owned()];
        assert_eq!(other_keys(&match_key("BBC One"), &others), ["bbc1"], "its own name's, and empty, left out");
    }
}
